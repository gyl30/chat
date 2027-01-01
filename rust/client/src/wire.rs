mod feedback;

use chat_protocol::{MAX_REQUEST_SIZE, request};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    time::Duration,
};
use tokio::{
    net::TcpStream,
    time::{Instant, timeout, timeout_at},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error as WsError, Message, error::ProtocolError},
};

const HEARTBEAT: Duration = Duration::from_secs(30);
const GRACE: Duration = Duration::from_secs(10);

pub enum Error {
    Disconnected,
    Transport(&'static str),
    Rejected(String),
    Revoked,
    MissingUpload,
}

impl Error {
    pub fn reason(self) -> String {
        match self {
            Self::Disconnected => "连接已断开".into(),
            Self::Transport(reason) => format!("无法连接服务器（{reason}）"),
            Self::Rejected(s) => s,
            Self::MissingUpload => "上传任务不存在或已失效".into(),
            Self::Revoked => "登录状态已失效，请重新登录".into(),
        }
    }
}

pub struct Reply {
    pub id: u64,
    pub code: Option<i64>,
    pub result: Result<Value, Error>,
}

pub struct Wire {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    id: u64,
    deadlines: BTreeMap<u64, Instant>,
    replies: VecDeque<Reply>,
    // read() 随时可能被 select! 丢弃，静默期限必须跨调用保存。
    idle: Instant,
    probing: bool,
}

pub fn encode(id: u64, method: &str, params: &Value) -> Result<String, Error> {
    let body = request(id, method, params.clone()).to_string();
    if body.len() > MAX_REQUEST_SIZE {
        return Err(Error::Rejected("请求超过 64 KiB，请缩短内容".into()));
    }
    Ok(body)
}

fn rejection(error: &Value) -> Error {
    let code = error["code"].as_i64().unwrap_or(0);
    let message = error["message"].as_str().unwrap_or("服务器返回错误");
    match code {
        -32001 | -32016 => return Error::Revoked,
        -32008 if message == "Upload unavailable" => return Error::MissingUpload,
        _ => {}
    }
    if let Some(text) = feedback::localized(message) {
        return Error::Rejected(text.into());
    }
    let reason = match code {
        -32602 => "输入内容不符合要求",
        -32002 => "该用户名已注册",
        -32004 => "好友关系已变更，请刷新后重试",
        -32005 => "用户不可用，请先添加好友",
        -32006 => "会话不可用或没有发送权限",
        -32007 => "消息不存在或已撤回",
        -32009 => "没有操作权限",
        -32014 => "邀请码不存在或已失效",
        -32015 => "当前处于禁言状态",
        -32017 => "当前密码不正确",
        -32018 => "服务器繁忙，请稍后重试",
        -32020 | -32021 => "对方不可用或已被屏蔽",
        -32022 => "账号已注销",
        _ => message,
    };
    Error::Rejected(reason.into())
}

pub fn unreachable(reason: &str) -> Error {
    Error::Rejected(format!("无法连接服务器（{reason}）"))
}

fn io_reason(error: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::ConnectionRefused => "拒绝连接".into(),
        ErrorKind::ConnectionReset => "连接被对方重置".into(),
        ErrorKind::TimedOut => "连接超时".into(),
        ErrorKind::HostUnreachable => "没有到主机的路由".into(),
        ErrorKind::NetworkUnreachable => "网络不可达".into(),
        _ => error.to_string(),
    }
}

impl Wire {
    pub async fn open(server: &str) -> Result<Self, Error> {
        let (socket, _) = timeout(Duration::from_secs(10), connect_async(server))
            .await
            .map_err(|_| unreachable("连接超时"))?
            .map_err(|e| match e {
                WsError::Http(r) if r.status().as_u16() == 503 => {
                    Error::Rejected("服务器繁忙，请稍后重试".into())
                }
                WsError::Io(e) => unreachable(&io_reason(&e)),
                e => unreachable(&e.to_string()),
            })?;
        Ok(Self {
            socket,
            id: 0,
            deadlines: BTreeMap::new(),
            replies: VecDeque::new(),
            idle: Instant::now() + HEARTBEAT,
            probing: false,
        })
    }

    pub async fn start(&mut self, method: &str, params: &Value) -> Result<u64, Error> {
        self.id += 1;
        let body = encode(self.id, method, params)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        let until = self
            .deadlines
            .first_key_value()
            .map_or(deadline, |(_, t)| *t);
        timeout_at(until, self.socket.send(Message::Text(body.into())))
            .await
            .map_err(|_| Error::Disconnected)?
            .map_err(|_| Error::Disconnected)?;
        self.deadlines.insert(self.id, deadline);
        Ok(self.id)
    }

    pub fn take_reply(&mut self, id: u64) -> Option<Reply> {
        self.replies.pop_back_if(|r| r.id == id)
    }

    pub fn next_reply(&mut self) -> Option<Reply> {
        self.replies.pop_front()
    }

    pub async fn read(&mut self) -> Result<Message, Error> {
        let received = if let Some((_, deadline)) = self.deadlines.first_key_value() {
            if *deadline <= Instant::now() {
                return Err(Error::Disconnected);
            }
            timeout_at(*deadline, self.socket.next())
                .await
                .map_err(|_| Error::Disconnected)?
        } else {
            self.next_or_probe().await?
        };
        self.idle = Instant::now() + HEARTBEAT;
        self.probing = false;
        match received {
            Some(Ok(frame)) => Ok(frame),
            Some(Err(WsError::Protocol(ProtocolError::ResetWithoutClosingHandshake))) => {
                Err(Error::Transport("eof"))
            }
            Some(Err(WsError::Io(error))) => Err(Error::Transport(match error.kind() {
                std::io::ErrorKind::UnexpectedEof => "eof",
                std::io::ErrorKind::ConnectionReset => "连接被对方重置",
                std::io::ErrorKind::TimedOut => "连接超时",
                _ => "网络连接异常",
            })),
            _ => Err(Error::Disconnected),
        }
    }

    async fn next_or_probe(&mut self) -> Result<Option<Result<Message, WsError>>, Error> {
        if !self.probing {
            if let Ok(received) = timeout_at(self.idle, self.socket.next()).await {
                return Ok(received);
            }
            self.probing = true;
            self.idle = Instant::now() + GRACE;
            timeout_at(
                self.idle,
                self.socket.send(Message::Ping(Default::default())),
            )
            .await
            .map_err(|_| Error::Disconnected)?
            .map_err(|_| Error::Disconnected)?;
        }
        timeout_at(self.idle, self.socket.next())
            .await
            .map_err(|_| Error::Disconnected)
    }

    pub async fn dispatch(&mut self, frame: Message) -> Result<Option<(String, Value)>, Error> {
        match frame {
            Message::Ping(_) => timeout(Duration::from_secs(30), self.socket.flush())
                .await
                .map_err(|_| Error::Disconnected)?
                .map_err(|_| Error::Disconnected)?,
            Message::Pong(_) => {}
            Message::Text(text) => {
                let mut response: Value =
                    serde_json::from_str(&text).map_err(|_| Error::Disconnected)?;
                if response["jsonrpc"] != "2.0" {
                    return Err(Error::Disconnected);
                }
                if let Some(id) = response["id"].as_u64() {
                    self.deadlines.remove(&id).ok_or(Error::Disconnected)?;
                    let code = response["error"]["code"].as_i64();
                    let result = if let Some(err) = response.get("error") {
                        match rejection(err) {
                            Error::Revoked => return Err(Error::Revoked),
                            error => Err(error),
                        }
                    } else {
                        Ok(response
                            .get_mut("result")
                            .map(Value::take)
                            .ok_or(Error::Disconnected)?)
                    };
                    self.replies.push_back(Reply { id, code, result });
                    return Ok(None);
                }
                if let Some(method) = response["method"].as_str().map(str::to_owned) {
                    if method == "login_session_revoked" {
                        return Err(Error::Revoked);
                    }
                    return Ok(Some((method, response["params"].take())));
                }
            }
            _ => return Err(Error::Disconnected),
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn specific_rejections_take_precedence_over_generic_codes() {
        for (code, message, expected) in [
            (
                -32602,
                "The owner cannot be an administrator",
                "群主不能设为管理员",
            ),
            (-32007, "Poll closed", "投票已结束"),
            (
                -32006,
                "Communication not allowed",
                "你们还不是好友，无法发送",
            ),
            (-32009, "unknown", "没有操作权限"),
        ] {
            assert_eq!(
                rejection(&json!({"code":code, "message":message})).reason(),
                expected
            );
        }
    }

    #[test]
    fn only_missing_uploads_can_be_discarded_after_a_rejection() {
        for (code, message, missing) in [
            (-32008, "Upload unavailable", true),
            (-32008, "Device authentication required", false),
            (-32008, "Upload paused", false),
            (-32008, "Part size or ETag mismatch", false),
            (-32006, "Upload unavailable", false),
        ] {
            assert_eq!(
                matches!(
                    rejection(&json!({"code":code,"message":message})),
                    Error::MissingUpload
                ),
                missing
            );
        }
    }

    #[test]
    fn checks_the_complete_utf8_request() {
        let params = json!({"text":"中".repeat(21845)});
        assert!(matches!(
            encode(1, "send_message", &params),
            Err(Error::Rejected(_))
        ));
        assert!(encode(1, "send_message", &json!({"text":"短消息"})).is_ok());
    }
}
