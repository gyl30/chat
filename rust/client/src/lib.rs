pub mod channel;
pub mod conversations;
pub mod media;
pub mod merge;
mod navigation;
mod posting;
mod presence;
mod preview;
mod receipts;
mod registration;
mod revisions;
mod session;
mod store;
mod transfer;
mod typing;
mod wire;

pub use chat_protocol::valid_password;
pub use navigation::{Recent, RoomFilter, adjacent_conversation};
pub use posting::Posting;
pub use presence::Presence;
pub use preview::{conversation_preview, pinned_summary, preview_prefix, utf16_prefix};
pub use receipts::{Readers, Receipt, Receipts};
pub use registration::validate_registration;
pub use revisions::{MessageRevision, PageChanges};
pub use store::{PICTURES, private_directory};
pub use transfer::{DownloadSource, Transfer, Upload};
pub use typing::{Typing, natural_compare};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use url::Url;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Draft {
    pub conversation: i64,
    pub text: String,
    pub reply_to: i64,
    pub markdown: bool,
    pub mention_all: bool,
    pub edited: i64,
}

pub fn attachment_caption(text: &str) -> Result<Option<&str>, &'static str> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    if text.chars().count() > 1024 || text.contains('\0') {
        return Err("附件说明最多 1024 个字符，不能包含空字符");
    }
    Ok(Some(text))
}

impl Draft {
    pub fn picture_caption(&self) -> Option<&str> {
        if self.markdown || self.mention_all {
            return None;
        }
        attachment_caption(&self.text).ok().flatten()
    }

    pub fn message(&self) -> Value {
        let mut payload = json!({"conversation": self.conversation,"text":self.text,
            "markdown":self.markdown,"mention_all":self.mention_all});
        if self.reply_to > 0 {
            payload["reply_to"] = self.reply_to.into();
        }
        payload
    }
}

#[derive(Clone, Debug)]
pub struct Pending {
    pub id: i64,
    pub params: Value,
    pub created: Option<i64>,
    pub state: OutboxState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutboxState {
    Queued,
    Sending,
    Failed(String),
}

impl Pending {
    pub fn failure(&self) -> Option<&str> {
        match &self.state {
            OutboxState::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    pub fn removable(&self) -> bool {
        self.state != OutboxState::Sending
    }

    pub fn status(&self) -> &str {
        match &self.state {
            OutboxState::Queued => "等待发送",
            OutboxState::Sending => "正在发送",
            OutboxState::Failed(reason) => reason,
        }
    }

    /// 完整正文，合并转发、转发和投票没有可直接显示的正文。
    pub fn text(&self) -> Option<&str> {
        self.params["text"]
            .as_str()
            .filter(|_| self.params["poll_options"].is_null())
    }

    pub fn preview(&self) -> String {
        if let Some(ids) = self.params["bundle"].as_array() {
            format!("[合并转发] {} 条消息", ids.len())
        } else if let Some(id) = self.params["forward"].as_i64() {
            format!("[转发] 消息 #{id}")
        } else if self.params["poll_options"].is_array() {
            format!("[投票] {}", conversation_preview(&self.params))
        } else {
            conversation_preview(&self.params)
        }
    }
}

pub struct Login {
    pub server: String,
    pub username: String,
    pub password: String,
    pub register: bool,
}

/// 请求没有成功的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub reason: String,
    /// 服务器给出的错误码；没有收到答复时为空。
    pub code: Option<i64>,
}

impl Refusal {
    /// 服务器明确没有接受内容或发言，而不是结果未知。
    pub fn definite(&self) -> bool {
        matches!(self.code, Some(-32602 | -32015))
    }
}

impl From<&str> for Refusal {
    fn from(reason: &str) -> Self {
        Self {
            reason: reason.into(),
            code: None,
        }
    }
}

/// 由调用方决定消息编号，重试时沿用同一个编号不会重复发送。
pub fn new_client_id() -> i64 {
    rand::random_range(1..=i64::MAX)
}

pub enum Command {
    Call(&'static str, Value),
    Request(
        &'static str,
        Value,
        tokio::sync::oneshot::Sender<Result<Value, Refusal>>,
    ),
    Send(Value, Option<Draft>),
    Save(Draft),
    Upload(Upload, tokio::sync::oneshot::Sender<Result<(), String>>),
    ForgetUpload(i64),
    Retry(i64),
    Remove(i64),
    /// 重新核对会话列表。
    Refresh,
    /// 不等倒计时，立即重连。
    Reconnect,
    Logout,
}

/// 登录或重连进行到哪一步。连上之后由 `Online` 表示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Connecting,
    Registering,
    SigningIn,
    /// 上一次尝试失败，这些秒之后再试。
    Waiting(u64),
}

/// 会话结束的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// 用户退出，服务器已确认。
    Quit,
    /// 用户退出，本机凭证已清除，服务器没有确认。
    Unconfirmed(String),
    /// 在其他设备上被退出。
    Revoked,
    Deleted,
    /// 已登录过的会话无法恢复。
    ResumeFailed(String),
    /// 恢复会话时服务器不再承认这次登录。
    Expired,
    /// 没能登录。
    Failed(String),
}

#[derive(Clone, Debug)]
pub enum Event {
    /// 尚未连接，先显示上次登录的本地副本。
    Restored(i64),
    Online(i64),
    Offline,
    Progress(Progress),
    LoggedOut(Ending),
    Notification(String, Value),
    Conversations(conversations::ListUpdate),
    /// 收发消息或已读改变的一个会话，先于对应的通知或回复送达。
    Conversation(Value),
    /// 打开会话时先显示的本地内容，正式结果仍由 `get_messages` 的回复给出。
    StoredPage {
        conversation: i64,
        result: Value,
    },
    Reply {
        method: &'static str,
        params: Value,
        result: Value,
    },
    Queued(Draft),
    QueueFailed(Draft, String),
    Draft(Draft),
    /// 服务端校正了超前的编辑时间，只替换已提交的草稿版本。
    DraftAdjusted {
        submitted: i64,
        draft: Draft,
    },
    Outbox(Vec<Pending>),
    Uploads(Vec<Upload>),
    CallFailed {
        method: &'static str,
        reason: String,
    },
    Error(String),
}

pub struct Client {
    commands: mpsc::Sender<Command>,
    directory: std::path::PathBuf,
}

impl Client {
    /// 命令交给持有接收端的一方处理，不建立网络连接。
    pub fn from_parts(commands: mpsc::Sender<Command>, directory: std::path::PathBuf) -> Self {
        Self {
            commands,
            directory,
        }
    }

    /// 当前账号的本地数据目录。
    pub fn directory(&self) -> &std::path::Path {
        &self.directory
    }

    pub fn connect(mut login: Login) -> Result<(Self, ReceiverStream<Event>), String> {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let invalid = || "无法连接服务器（无效的参数）";
        let url = Url::parse(&login.server).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "ws" | "wss")
            || !url.has_host()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(invalid().into());
        }
        login.server = url.to_string();
        let directory = store::Store::directory(&login.server, &login.username)?;
        let (commands, rx) = mpsc::channel(128);
        let (events, stream) = mpsc::channel(128);
        std::thread::Builder::new()
            .name("chat-session".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                let result = match runtime {
                    Ok(rt) => rt.block_on(session::run(login, rx, &events)),
                    Err(e) => Err(Ending::Failed(e.to_string())),
                };
                if let Err(e) = result {
                    let _ = events.blocking_send(Event::LoggedOut(e));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok((
            Self::from_parts(commands, directory),
            ReceiverStream::new(stream),
        ))
    }

    pub fn submit(&self, command: Command) -> Result<(), &'static str> {
        self.commands.try_send(command).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => "请求过多，请稍后重试",
            mpsc::error::TrySendError::Closed(_) => "连接已关闭",
        })
    }
}

#[cfg(test)]
mod caption_tests {
    use super::*;

    #[test]
    fn images_preserve_the_draft_and_leave_message_options_to_text() {
        let mut draft = Draft {
            text: "  第一行\n第二行  ".into(),
            ..Draft::default()
        };
        assert_eq!(draft.picture_caption(), Some("  第一行\n第二行  "));
        draft.markdown = true;
        assert_eq!(draft.picture_caption(), None);
        draft.markdown = false;
        draft.mention_all = true;
        assert_eq!(draft.picture_caption(), None);
        draft.mention_all = false;
        draft.text = "图".repeat(1024);
        assert_eq!(draft.picture_caption(), Some(draft.text.as_str()));
        draft.text.push(' ');
        assert!(attachment_caption(&draft.text).is_err());
        assert_eq!(draft.picture_caption(), None);
        assert!(attachment_caption("图\0片").is_err());
        assert_eq!(attachment_caption("  \n"), Ok(None));
    }
}
