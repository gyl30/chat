mod list;
mod outbox;
mod pages;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;

use crate::{
    Command, Draft, Ending, Event, Login, OutboxState, Progress, Refusal, Upload,
    store::{RoomRejection, Store},
    wire::{self, Error, Reply, Wire},
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use tokio::{
    sync::{
        mpsc::{Receiver, Sender},
        oneshot,
    },
    time::{self, Duration},
};

type Result<T> = std::result::Result<T, Error>;

/// 连续失败后每次等待的秒数，之后一直使用最后一档。
const DELAYS: [u64; 5] = [1, 2, 4, 8, 15];

impl From<Error> for Ending {
    fn from(error: Error) -> Self {
        match error {
            Error::Revoked => Self::Revoked,
            error => Self::Failed(error.reason()),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Rejected("本地数据读写失败，请检查磁盘与文件权限".into())
    }
}

/// 已发出、尚未收到回复的请求。
enum Waiting {
    Call {
        method: &'static str,
        ticket: u64,
        params: Value,
    },
    Request {
        method: &'static str,
        params: Value,
        reply: oneshot::Sender<std::result::Result<Value, Refusal>>,
    },
    Sync,
    Page(pages::Load),
    Draft(Value),
    Receipt(Upload),
}

/// 只在一次连接内有效的状态。
#[derive(Default)]
struct Link {
    sending: outbox::Sending,
    waiting: HashMap<u64, Waiting>,
    tickets: u64,
    /// 回复可能乱序到达，同一方法的结果仍按请求顺序交给界面。
    replies: HashMap<&'static str, VecDeque<(u64, Option<Event>)>>,
    sync: list::Progress,
    /// 本次连接内已补齐的会话，此后由实时通知保持最新。
    fresh: HashSet<i64>,
    refreshes: VecDeque<i64>,
}

struct Session<'a> {
    store: Store,
    /// 尚未登录过时为零。
    user: i64,
    list: list::List,
    link: Link,
    commands: Receiver<Command>,
    events: &'a Sender<Event>,
}

pub async fn run(
    login: Login,
    commands: Receiver<Command>,
    events: &Sender<Event>,
) -> std::result::Result<(), Ending> {
    let store = Store::open(&login.server, &login.username).map_err(Ending::Failed)?;
    Session::new(store, commands, events).run(login).await
}

/// 只用于登录和退出，期间到达的通知没有意义。
async fn call(wire: &mut Wire, method: &str, params: &Value) -> Result<Value> {
    let id = wire.start(method, params).await?;
    loop {
        let frame = wire.read().await.map_err(|_| Error::Disconnected)?;
        wire.dispatch(frame).await?;
        if let Some(reply) = wire.take_reply(id) {
            return reply.result;
        }
    }
}

async fn sign_in(
    login: &Login,
    secret: String,
    token: Option<String>,
    retrying: bool,
    events: &Sender<Event>,
) -> Result<(Wire, Value)> {
    let resuming = login.password.is_empty();
    if resuming && token.is_none() {
        return Err(Error::Rejected("没有可恢复的登录，请输入密码".into()));
    }
    let report = async |step| {
        events
            .send(Event::Progress(step))
            .await
            .map_err(|_| Error::Disconnected)
    };
    report(Progress::Connecting).await?;
    let mut wire = Wire::open(&login.server)
        .await
        .map_err(|e| if retrying { Error::Disconnected } else { e })?;
    let response = if resuming {
        report(Progress::SigningIn).await?;
        call(
            &mut wire,
            "resume_session",
            &json!({"token":token,"device_secret":secret}),
        )
        .await?
    } else {
        if login.register {
            report(Progress::Registering).await?;
            call(
                &mut wire,
                "register",
                &json!({"username":login.username,"password":login.password}),
            )
            .await?;
        }
        report(Progress::SigningIn).await?;
        call(&mut wire, "authenticate", &json!({"username":login.username,"password":login.password,
            "device_secret":secret,"device_name":device_name(),"client_type":format!("{} desktop",std::env::consts::OS)})).await?
    };
    Ok((wire, response))
}

/// 与 Qt 客户端相同，使用系统的完整名称，最多 32 个字符。
fn device_name() -> String {
    let release = ["/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    release
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map(|name| name.trim_matches(['"', '\'']))
        .filter(|name| !name.is_empty())
        .unwrap_or(std::env::consts::OS)
        .chars()
        .take(32)
        .collect()
}

fn changes_list(method: &str) -> bool {
    !["get_", "list_", "search_", "query_"]
        .iter()
        .any(|prefix| method.starts_with(prefix))
        && !method.ends_with("_attachment")
        && !matches!(
            method,
            "message_search_scopes"
                | "set_typing"
                | "set_draft"
                | "set_message_bookmark"
                | "upload_avatar_chunk"
                | "cancel_avatar_upload"
                | "change_password"
                | "revoke_login_session"
                | "revoke_other_login_sessions"
        )
}

impl<'a> Session<'a> {
    fn new(store: Store, commands: Receiver<Command>, events: &'a Sender<Event>) -> Self {
        Self {
            store,
            user: 0,
            list: Default::default(),
            link: Default::default(),
            commands,
            events,
        }
    }

    async fn emit(&self, event: Event) -> Result<()> {
        self.events
            .send(event)
            .await
            .map_err(|_| Error::Disconnected)
    }

    fn reserve(&mut self, method: &'static str) -> u64 {
        self.link.tickets += 1;
        let ticket = self.link.tickets;
        self.link
            .replies
            .entry(method)
            .or_default()
            .push_back((ticket, None));
        ticket
    }

    async fn settle(&mut self, method: &'static str, ticket: u64, event: Event) -> Result<()> {
        let queue = self.link.replies.entry(method).or_default();
        if let Some(slot) = queue.iter_mut().find(|(id, _)| *id == ticket) {
            slot.1 = Some(event);
        }
        let mut ready = Vec::new();
        while let Some((_, event)) = queue.pop_front_if(|(_, event)| event.is_some()) {
            ready.extend(event);
        }
        for event in ready {
            self.emit(event).await?;
        }
        Ok(())
    }

    async fn start(
        &mut self,
        wire: &mut Wire,
        method: &str,
        params: &Value,
        waiting: Waiting,
    ) -> Result<()> {
        let id = wire.start(method, params).await?;
        self.link.waiting.insert(id, waiting);
        Ok(())
    }

    async fn notified(&mut self, wire: &mut Wire, method: String, params: Value) -> Result<()> {
        let room = params["conversation"].as_i64().filter(|id| *id > 0);
        match method.as_str() {
            "message" => self.received(wire, &params).await?,
            "message_updated" => self.updated(wire, &params).await?,
            "reaction" | "poll_updated" => {
                if let Some(room) = room {
                    self.store.save_activity(room, &params)?;
                    self.overtake_first(room);
                }
            }
            "read" if params["user"] == self.user => {
                self.read(wire, &params["conversation"], &params["message"])
                    .await?;
            }
            "conversation" if params["removed"] == true => {
                if let Some(room) = room {
                    if self
                        .store
                        .reject_room(room, "会话不可用", RoomRejection::Removed)?
                    {
                        self.outbox().await?;
                    }
                    self.leave(room)?;
                }
                self.sync(wire).await?;
            }
            "conversation" | "conversation_view" | "join_request" | "contacts_changed"
            | "friendship" | "blocks_changed" | "profile_changed" | "avatar" => {
                if params["action"] == "clear"
                    && let (Some(room), Some(through)) = (room, params["through"].as_i64())
                {
                    self.store.clear_history(room, through)?;
                }
                self.sync(wire).await?;
            }
            _ => {}
        }
        self.emit(Event::Notification(method, params)).await
    }

    /// 上次登录留下的会话列表和待发送内容，不等待连接即可显示。
    async fn restore(&mut self) -> Result<()> {
        let Some(user) = self.store.last_user()? else {
            return Ok(());
        };
        if !self.load_list()? {
            return Ok(());
        }
        self.user = user;
        self.emit(Event::Restored(user)).await?;
        self.emit(self.whole_list(false)).await?;
        self.unsent().await
    }

    async fn unsent(&self) -> Result<()> {
        self.outbox().await?;
        self.emit(Event::Uploads(self.store.uploads()?)).await?;
        for value in self.store.drafts(false)? {
            if let Ok(d) = serde_json::from_value(value) {
                self.emit(Event::Draft(d)).await?;
            }
        }
        Ok(())
    }

    async fn run(&mut self, mut login: Login) -> std::result::Result<(), Ending> {
        if login.password.is_empty() {
            self.restore().await?;
        }
        let mut failures = 0;
        loop {
            let resuming = self.user != 0;
            let outcome = match self.attempt(&login).await? {
                Some(outcome) => outcome,
                None => return Ok(()),
            };
            match outcome {
                Ok((mut wire, response)) => {
                    if response["authenticated"] != true {
                        return Err(if resuming {
                            self.store.forget(false).map_err(Error::from)?;
                            Ending::Expired
                        } else {
                            Ending::Failed("用户名或密码错误".into())
                        });
                    }
                    login.password.clear();
                    if self.serve(&mut wire, &response).await? {
                        return Ok(());
                    }
                    failures = 0;
                    continue;
                }
                Err(Error::Disconnected) if resuming => {}
                Err(error) => {
                    if matches!(error, Error::Revoked) {
                        self.store.forget(false).map_err(Error::from)?;
                    }
                    let reason = error.reason();
                    return Err(if resuming {
                        Ending::ResumeFailed(reason)
                    } else {
                        Ending::Failed(reason)
                    });
                }
            }
            let delay = DELAYS[failures.min(DELAYS.len() - 1)];
            failures += 1;
            self.emit(Event::Progress(Progress::Waiting(delay))).await?;
            if !self.wait(Duration::from_secs(delay)).await? {
                return Ok(());
            }
        }
    }

    /// 连接并登录一次。期间用户退出时返回 None。
    async fn attempt(&mut self, login: &Login) -> Result<Option<Result<(Wire, Value)>>> {
        let (secret, token) = self.store.credentials()?;
        let attempt = sign_in(login, secret, token, self.user != 0, self.events);
        tokio::pin!(attempt);
        loop {
            tokio::select! {
                outcome = &mut attempt => return Ok(Some(outcome)),
                cmd = self.commands.recv(), if self.user != 0 => {
                    if !self.offline(cmd).await? { return Ok(None) }
                }
            }
        }
    }

    /// 倒计时结束或用户要求立即重连时返回 true，用户退出时返回 false。
    async fn wait(&mut self, delay: Duration) -> Result<bool> {
        let wait = time::sleep(delay);
        tokio::pin!(wait);
        loop {
            tokio::select! {
                () = &mut wait => return Ok(true),
                cmd = self.commands.recv() => match cmd {
                    Some(Command::Reconnect) => return Ok(true),
                    cmd => if !self.offline(cmd).await? { return Ok(false) },
                },
            }
        }
    }

    /// 登录成功后一直运行到断线或会话结束，返回会话是否已经结束。
    async fn serve(&mut self, wire: &mut Wire, response: &Value) -> Result<bool> {
        let known = self.user;
        let user = response["user"]
            .as_i64()
            .filter(|id| *id > 0)
            .ok_or(Error::Disconnected)?;
        if known != 0 && known != user {
            self.store.forget(false)?;
            return Err(Error::Revoked);
        }
        self.store
            .login(user, response["token"].as_str().filter(|s| !s.is_empty()))?;
        self.user = user;
        self.emit(Event::Online(user)).await?;
        if known == 0 && self.load_list()? {
            self.emit(self.whole_list(false)).await?;
        }
        match self.online(wire).await {
            Err(error @ Error::Transport(_)) => self.emit(Event::Error(error.reason())).await?,
            Err(Error::Disconnected) => {}
            Err(Error::Revoked) => {
                self.store.forget(false)?;
                return Err(Error::Revoked);
            }
            result => return result.map(|()| true),
        }
        self.link = Default::default();
        self.outbox().await?;
        self.emit(Event::Offline).await?;
        Ok(false)
    }

    /// 没有连接时处理界面的命令，返回是否继续运行。
    async fn offline(&mut self, cmd: Option<Command>) -> Result<bool> {
        match cmd {
            None => return Ok(false),
            Some(Command::Logout) => {
                self.store.forget(false)?;
                let reason = wire::unreachable("Not connected").reason();
                self.emit(Event::LoggedOut(Ending::Unconfirmed(reason)))
                    .await?;
                return Ok(false);
            }
            Some(Command::Retry(_)) => {
                self.emit(Event::Error("网络断开，恢复连接后再试".into()))
                    .await?;
            }
            Some(cmd) => self.local(cmd, None).await?,
        }
        Ok(true)
    }

    async fn outbox(&self) -> Result<()> {
        let mut pending = self.store.pending()?;
        for item in &mut pending {
            if self.link.sending.contains(item.id) {
                item.state = OutboxState::Sending;
            }
        }
        self.emit(Event::Outbox(pending)).await
    }

    async fn local(&mut self, cmd: Command, wire: Option<&mut Wire>) -> Result<()> {
        match cmd {
            Command::Save(d) => {
                self.store.save(&d, true)?;
                return Ok(());
            }
            Command::Send(params, draft) => {
                if let Err(e) = outbox::enqueue(&mut self.store, params, draft.as_ref()) {
                    return self
                        .emit(match draft {
                            Some(d) => Event::QueueFailed(d, e.reason()),
                            None => Event::Error(e.reason()),
                        })
                        .await;
                }
                if let Some(d) = draft {
                    self.emit(Event::Queued(d)).await?
                }
            }
            Command::Upload(upload, ack) => {
                let result = self
                    .store
                    .track(&upload)
                    .map_err(|_| "保存上传任务失败".to_string());
                let _ = ack.send(result);
                return self.emit(Event::Uploads(self.store.uploads()?)).await;
            }
            Command::ForgetUpload(id) => {
                return self.forget_upload(id).await;
            }
            Command::Retry(id) | Command::Remove(id) => {
                let changed = match cmd {
                    Command::Retry(_) => self.store.retry(id)?,
                    _ => self.store.remove(id)?,
                };
                if !changed {
                    return self
                        .emit(Event::Error("待发送消息已更新，请重新打开发件箱".into()))
                        .await;
                }
            }
            Command::Request(_, _, reply) => {
                let _ = reply.send(Err("网络断开，恢复连接后再试".into()));
                return Ok(());
            }
            Command::Call("set_typing", _) | Command::Refresh | Command::Reconnect => {
                return Ok(());
            }
            Command::Call("get_messages", params) => return self.stored_page(params).await,
            Command::Call(method, _) => {
                return self
                    .emit(Event::CallFailed {
                        method,
                        reason: "网络断开，恢复连接后再试".into(),
                    })
                    .await;
            }
            Command::Logout => {
                return self
                    .emit(Event::Error("网络断开，恢复连接后再试".into()))
                    .await;
            }
        }
        if let Some(wire) = wire {
            self.link.sending.flush(&self.store, wire).await?;
        }
        self.outbox().await
    }

    async fn sync_drafts(&mut self, wire: &mut Wire) -> Result<()> {
        for params in self.store.drafts(true)? {
            let submitted = self.link.waiting.values().any(
                |w| matches!(w, Waiting::Draft(p) if p["conversation"] == params["conversation"]),
            );
            if !submitted {
                self.start(wire, "set_draft", &params, Waiting::Draft(params.clone()))
                    .await?;
            }
        }
        Ok(())
    }

    async fn draft_saved(&self, params: Value, result: Result<Value>) -> Result<()> {
        match result {
            Ok(result) => {
                if let Ok(draft) = serde_json::from_value::<Draft>(result)
                    && params["conversation"] == draft.conversation
                    && let Some(submitted) = params["edited"].as_i64()
                {
                    if draft.edited < submitted {
                        if self.store.adjust_draft(submitted, &draft)? {
                            self.emit(Event::DraftAdjusted { submitted, draft }).await?;
                        }
                    } else {
                        self.store.save(&draft, false)?;
                        self.emit(Event::Draft(draft)).await?;
                    }
                }
            }
            Err(Error::Rejected(_)) => {
                if let Ok(d) = serde_json::from_value(params) {
                    self.store.save(&d, false)?;
                }
            }
            Err(e) => return Err(e),
        }
        Ok(())
    }

    async fn forget_upload(&self, id: i64) -> Result<()> {
        self.store.forget_upload(id)?;
        self.emit(Event::Uploads(self.store.uploads()?)).await
    }

    async fn check_receipt(&self, job: Upload, result: Result<Value>) -> Result<()> {
        match result {
            Ok(status) => {
                let receipt = &status["message"];
                if receipt["from"] == self.user && job.matches_receipt(receipt) {
                    self.forget_upload(job.id).await?;
                }
            }
            // 任务可能已过期。没有发布回执时保留本地记录，供用户重传或移除。
            Err(Error::Rejected(_) | Error::MissingUpload) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    // 注销、取消上传和草稿同步必须在会话内完成，即便发起请求的窗口已经关闭。
    async fn finish_call(
        &mut self,
        wire: &mut Wire,
        method: &'static str,
        params: &Value,
        result: Result<Value>,
    ) -> Result<Option<Value>> {
        if method == "cancel_attachment" {
            let id = params["upload"]
                .as_i64()
                .filter(|&id| id > 0)
                .ok_or_else(|| Error::Rejected("上传任务无效".into()))?;
            let value = match result {
                Ok(value) if value["cancelled"] == true => value,
                Err(Error::MissingUpload) => json!({"cancelled":false}),
                Ok(_) => return Err(Error::Rejected("服务器未确认取消上传".into())),
                Err(error) => return Err(error),
            };
            self.forget_upload(id).await?;
            return Ok(Some(value));
        }
        let result = match result {
            Err(e @ Error::MissingUpload) => return Err(Error::Rejected(e.reason())),
            value => value?,
        };
        match method {
            "delete_account" if result["deleted"] == true => {
                self.store.forget(true)?;
                self.emit(Event::LoggedOut(Ending::Deleted)).await?;
                return Ok(None);
            }
            "get_drafts" => {
                for draft in result["drafts"].as_array().into_iter().flatten() {
                    if let Ok(d) = serde_json::from_value::<Draft>(draft.clone()) {
                        self.store.save(&d, false)?;
                        self.emit(Event::Draft(d)).await?;
                    }
                }
            }
            "mark_read" => {
                self.read(wire, &params["conversation"], &result["message"])
                    .await?;
            }
            "finish_attachment" | "send_message" => self.received(wire, &result).await?,
            "edit_message" | "delete_message" => self.updated(wire, &result).await?,
            "set_message_reaction" | "vote_poll" | "close_poll" | "get_poll" => {
                if let Some(room) = params["conversation"].as_i64() {
                    let mut update = result.clone();
                    update["message"] = params["message"].clone();
                    self.store.save_activity(room, &update)?;
                }
            }
            _ if changes_list(method) => self.sync(wire).await?,
            _ => {}
        }
        Ok(Some(result))
    }

    /// 处理一条回复，返回是否继续运行。
    async fn complete(&mut self, wire: &mut Wire, reply: Reply) -> Result<bool> {
        if let Some(params) = self.link.sending.take(reply.id) {
            self.finish_send(wire, params, reply).await?;
            self.link.sending.flush(&self.store, wire).await?;
            self.outbox().await?;
            return Ok(true);
        }
        let waiting = self
            .link
            .waiting
            .remove(&reply.id)
            .ok_or(Error::Disconnected)?;
        match waiting {
            Waiting::Sync => self.synced(wire, reply.result).await?,
            Waiting::Page(load) => self.page_loaded(wire, load, reply.result).await?,
            Waiting::Draft(params) => self.draft_saved(params, reply.result).await?,
            Waiting::Receipt(job) => self.check_receipt(job, reply.result).await?,
            Waiting::Request {
                method,
                params,
                reply: receiver,
            } => {
                let code = reply.code;
                let result = match self.finish_call(wire, method, &params, reply.result).await {
                    Ok(Some(value)) => Ok(value),
                    Ok(None) => return Ok(false),
                    Err(Error::Rejected(reason)) => Err(Refusal { reason, code }),
                    Err(e) => return Err(e),
                };
                let _ = receiver.send(result);
            }
            Waiting::Call {
                method,
                ticket,
                mut params,
            } => {
                let event = match self.finish_call(wire, method, &params, reply.result).await {
                    Ok(None) => return Ok(false),
                    Ok(Some(result)) => {
                        if method == "change_password" {
                            params = Value::Null
                        }
                        Event::Reply {
                            method,
                            params,
                            result,
                        }
                    }
                    Err(Error::Rejected(reason)) => Event::CallFailed { method, reason },
                    Err(e) => return Err(e),
                };
                self.settle(method, ticket, event).await?;
            }
        }
        Ok(true)
    }

    async fn handle(&mut self, wire: &mut Wire, cmd: Command) -> Result<bool> {
        match cmd {
            Command::Logout => {
                self.store.forget(false)?;
                let ending = match call(wire, "logout_session", &json!({})).await {
                    Ok(_) | Err(Error::Revoked) => Ending::Quit,
                    Err(e) => Ending::Unconfirmed(e.reason()),
                };
                self.emit(Event::LoggedOut(ending)).await?;
                return Ok(false);
            }
            Command::Refresh => self.sync(wire).await?,
            Command::Request(method, params, reply) if !reply.is_closed() => {
                match wire.start(method, &params).await {
                    Ok(id) => {
                        self.link.waiting.insert(
                            id,
                            Waiting::Request {
                                method,
                                params,
                                reply,
                            },
                        );
                    }
                    Err(Error::Rejected(reason)) => {
                        let _ = reply.send(Err(Refusal { reason, code: None }));
                    }
                    Err(e) => return Err(e),
                }
            }
            Command::Request(..) => {}
            Command::Call("get_messages", params) => self.open_page(wire, params).await?,
            Command::Call(method, params) => {
                let ticket = self.reserve(method);
                match wire.start(method, &params).await {
                    Ok(id) => {
                        self.link.waiting.insert(
                            id,
                            Waiting::Call {
                                method,
                                ticket,
                                params,
                            },
                        );
                    }
                    Err(Error::Rejected(reason)) => {
                        self.settle(method, ticket, Event::CallFailed { method, reason })
                            .await?
                    }
                    Err(e) => return Err(e),
                }
            }
            cmd => match self.local(cmd, Some(wire)).await {
                Err(Error::Rejected(reason)) => self.emit(Event::Error(reason)).await?,
                result => result?,
            },
        }
        Ok(true)
    }

    async fn online(&mut self, wire: &mut Wire) -> Result<()> {
        let mut interval = time::interval(Duration::from_millis(900));
        interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        self.link.sending.flush(&self.store, wire).await?;
        self.sync(wire).await?;
        self.unsent().await?;
        let mut unconfirmed = self.store.uploads()?;
        unconfirmed.retain(|job| job.confirmed == job.size);
        loop {
            while let Some(reply) = wire.next_reply() {
                if !self.complete(wire, reply).await? {
                    return Ok(());
                }
            }
            tokio::select! {
                frame = wire.read() => {
                    if let Some((method, params)) = wire.dispatch(frame?).await? {
                        self.notified(wire, method, params).await?;
                    }
                }
                _ = interval.tick() => {
                    self.sync_drafts(wire).await?;
                    self.sync_if_due(wire).await?;
                    // 登录和重连不等待整批上传查询；每轮最多核对一条已完成分片的任务。
                    if let Some(job) = unconfirmed.pop() {
                        let params = json!({"upload":job.id});
                        self.start(wire, "query_attachment", &params, Waiting::Receipt(job)).await?;
                    }
                },
                cmd = self.commands.recv() => {
                    let Some(cmd)=cmd else { return Ok(()) };
                    if let Command::Remove(id) | Command::Retry(id) = cmd
                        && self.link.sending.contains(id)
                    {
                        self.emit(Event::Error("消息正在发送，暂时无法操作".into())).await?;
                        continue;
                    }
                    if !self.handle(wire,cmd).await? {return Ok(())}
                }
            }
        }
    }
}
