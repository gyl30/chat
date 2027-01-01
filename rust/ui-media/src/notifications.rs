//! 桌面通知只保留展示所需的信息，预览关闭时不缓存正文或发送者。
use crate::{
    desktop::WindowAction,
    preferences::{self, qt},
};
use chat_client::{Event, MessageRevision, conversation_preview, preview_prefix};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FILE: &str = "notifications.json";
const LIMIT: usize = 64;
const READ_GRACE: Duration = Duration::from_millis(800);
const EXPIRY: Duration = Duration::from_secs(30);

#[derive(Copy, Clone, Serialize, Deserialize)]
pub struct Preferences {
    pub enabled: bool,
    pub preview: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        preferences::load(FILE).unwrap_or_else(|err| {
            // 配置文件损坏或无法读取时，不猜测用户是否允许展示内容。
            let first_run = err.kind() == io::ErrorKind::NotFound;
            let allowed = |key| first_run && qt::flag(key).unwrap_or(true);
            Self {
                enabled: allowed("notifications/desktop_enabled"),
                preview: allowed("notifications/show_preview"),
            }
        })
    }
}

pub struct Conversation<'a> {
    pub title: &'a str,
    pub group: bool,
    pub direct: bool,
    pub level: i64,
    pub mute_until: i64,
}

impl<'a> From<&'a Value> for Conversation<'a> {
    fn from(room: &'a Value) -> Self {
        Self {
            title: name(room),
            group: room["kind"] == "group",
            direct: room["kind"] == "direct",
            level: room["notification_level"].as_i64().unwrap_or_default(),
            mute_until: room["mute_until"].as_i64().unwrap_or_default(),
        }
    }
}

impl Conversation<'_> {
    fn allows(&self, mentioned: bool, now: i64) -> bool {
        match self.level {
            0 => true,
            1 => !self.group || mentioned,
            2 => self.mute_until > 0 && self.mute_until <= now,
            _ => false,
        }
    }
}

fn name(value: &Value) -> &str {
    ["remark", "nickname", "username"]
        .iter()
        .filter_map(|key| value[*key].as_str())
        .find(|s| !s.is_empty())
        .unwrap_or("用户")
}

fn clip(text: &str, limit: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    preview_prefix(&line, limit).to_owned()
}

/// 通知正文，附件的说明与会话列表中的不同。
fn summary(message: &Value) -> String {
    let file = &message["attachment"];
    let text = if file["voice"].is_object() {
        return conversation_preview(message);
    } else if file.is_object() {
        let picture = file["media_type"]
            .as_str()
            .is_some_and(|kind| kind.starts_with("image/"));
        let caption = message["caption"].as_str().filter(|text| !text.is_empty());
        let shown = caption.or(file["filename"].as_str()).unwrap_or_default();
        format!("{}{shown}", if picture { "图片：" } else { "文件：" })
    } else {
        message["text"].as_str().unwrap_or_default().to_owned()
    };
    clip(&text, 120)
}

fn agent_progress(value: &Value) -> bool {
    if !value["username"]
        .as_str()
        .is_some_and(|s| s.starts_with("bot@"))
        || value["forwarded_user"].as_i64().unwrap_or(0) > 0
    {
        return false;
    }
    let Some(line) = value["text"].as_str().and_then(|s| s.lines().next()) else {
        return false;
    };
    let mut parts = line.split(" · ");
    let number = |s: &str| s.parse::<u64>().is_ok_and(|n| n > 0);
    parts
        .next()
        .and_then(|p| p.strip_prefix("任务 #"))
        .is_some_and(number)
        && parts.next().is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        })
        && parts.next() == Some("执行中")
        && parts
            .next()
            .is_none_or(|s| s.strip_prefix("接续 #").is_some_and(number))
        && parts.next().is_none()
}

struct Pending {
    conversation: i64,
    message: i64,
    queued: Instant,
    defer: bool,
    revision: MessageRevision,
    mentioned: bool,
    preview: Option<(String, String)>,
}

impl Pending {
    fn update(&mut self, value: &Value, user: i64, preview: bool) {
        self.revision = MessageRevision::of(value);
        self.mentioned = value["mention_all"] == true
            || value["mentions"]
                .as_array()
                .is_some_and(|mentions| mentions.iter().any(|m| m["user"] == user));
        self.preview = preview.then(|| (clip(name(value), 80), summary(value)));
    }

    fn content(&self, room: &Conversation<'_>) -> (String, String) {
        let Some((sender, body)) = &self.preview else {
            return ("Chat".into(), "收到新消息".into());
        };
        let title = if room.direct {
            sender.clone()
        } else {
            format!("{} · {sender}", clip(room.title, 80))
        };
        (title, body.clone())
    }
}

type Wakeup = Mutex<Option<WindowAction>>;

#[derive(Default)]
pub struct Notices {
    preferences: Preferences,
    pending: VecDeque<Pending>,
    streaming: VecDeque<(i64, i64)>,
    scope: Arc<Wakeup>,
}

impl Notices {
    pub(crate) fn take_activation(&self) -> Option<WindowAction> {
        self.scope.lock().unwrap().take()
    }
    pub fn preferences(&self) -> Preferences {
        self.preferences
    }

    pub fn set_preferences(&mut self, mut next: Preferences) -> io::Result<()> {
        let saved = preferences::save(FILE, next);
        if saved.is_err() {
            // 保存失败也立即收紧本次会话的隐私限制。
            next.enabled &= self.preferences.enabled;
            next.preview &= self.preferences.preview;
        }
        self.preferences = next;
        if !next.enabled || !next.preview {
            self.scope = Arc::default();
            if !next.enabled {
                self.pending.clear();
                self.streaming.clear();
            } else {
                for item in &mut self.pending {
                    item.preview = None;
                }
            }
        }
        saved
    }

    pub fn discard_through(&mut self, conversation: i64, message: i64) {
        self.streaming
            .retain(|&(room, id)| room != conversation || id > message);
        self.pending
            .retain(|item| item.conversation != conversation || item.message > message);
    }

    pub fn observe(&mut self, event: &Event, user: i64, defer_room: Option<i64>) {
        if matches!(event, Event::Offline | Event::LoggedOut(_)) {
            self.pending.clear();
            self.streaming.clear();
            self.scope = Arc::default();
            return;
        }
        let Event::Notification(kind, value) = event else {
            return;
        };
        let Some(conversation) = value["conversation"].as_i64().filter(|&id| id > 0) else {
            return;
        };
        if !self.preferences.enabled || user <= 0 {
            return;
        }
        match kind.as_str() {
            "conversation" if value["removed"] == true => {
                self.discard_through(conversation, i64::MAX)
            }
            "conversation_view" => match value["action"].as_str() {
                Some("hide" | "hidden" | "read") => self.discard_through(conversation, i64::MAX),
                Some("clear") => self
                    .discard_through(conversation, value["through"].as_i64().unwrap_or_default()),
                _ => {}
            },
            "read" if value["user"] == user => {
                self.discard_through(conversation, value["message"].as_i64().unwrap_or_default())
            }
            "message" | "message_updated" => {
                let Some(message) = value["id"].as_i64().filter(|&id| id > 0) else {
                    return;
                };
                let existing = self
                    .pending
                    .iter()
                    .position(|item| item.message == message && item.conversation == conversation);
                let key = (conversation, message);
                if value["deleted"] == true || value["hidden"] == true {
                    self.streaming.retain(|k| *k != key);
                    if let Some(i) = existing {
                        self.pending.remove(i);
                    }
                    return;
                }
                if value["from"]
                    .as_i64()
                    .is_none_or(|sender| sender <= 0 || sender == user)
                {
                    return;
                }
                let waiting = self.streaming.iter().position(|k| *k == key);
                if agent_progress(value) {
                    if kind == "message" && waiting.is_none() {
                        if self.streaming.len() == LIMIT {
                            self.streaming.pop_front();
                        }
                        self.streaming.push_back(key);
                    }
                    return;
                }
                if let Some(i) = waiting {
                    self.streaming.remove(i);
                }
                if let Some(i) = existing {
                    let item = &mut self.pending[i];
                    if MessageRevision::of(value) > item.revision {
                        item.update(value, user, item.preview.is_some());
                    }
                } else if kind == "message" || waiting.is_some() {
                    if self.pending.len() >= LIMIT {
                        self.pending.pop_front();
                    }
                    let mut item = Pending {
                        conversation,
                        message,
                        queued: Instant::now(),
                        defer: defer_room == Some(conversation),
                        revision: MessageRevision::Original,
                        mentioned: false,
                        preview: None,
                    };
                    item.update(value, user, self.preferences.preview);
                    self.pending.push_back(item);
                }
            }
            _ => {}
        }
    }

    pub fn flush<'a>(&mut self, room: impl Fn(i64) -> Option<Conversation<'a>>, complete: bool) {
        if self.pending.is_empty() {
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let scope = Arc::downgrade(&self.scope);
        self.collect(room, complete, Instant::now(), now, |(title, body)| {
            deliver(Alert {
                title,
                body,
                scope: scope.clone(),
                queued: Instant::now(),
            });
        });
    }

    fn collect<'a>(
        &mut self,
        room: impl Fn(i64) -> Option<Conversation<'a>>,
        complete: bool,
        tick: Instant,
        now: i64,
        mut emit: impl FnMut((String, String)),
    ) {
        self.pending.retain(|item| {
            let age = tick.saturating_duration_since(item.queued);
            if age >= EXPIRY {
                return false;
            }
            if item.defer && age < READ_GRACE {
                return true;
            }
            let Some(room) = room(item.conversation) else {
                return !complete;
            };
            if room.allows(item.mentioned, now) {
                emit(item.content(&room));
            }
            false
        });
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(test, target_os = "macos"))]
mod macos;
#[cfg(target_os = "linux")]
use linux::deliver;

struct Alert {
    title: String,
    body: String,
    scope: Weak<Wakeup>,
    queued: Instant,
}

#[cfg(any(test, not(target_os = "linux")))]
impl Alert {
    fn is_current(&self) -> bool {
        self.scope.strong_count() > 0 && self.queued.elapsed() < EXPIRY
    }
}

// 系统通知服务可能无响应。通知经有界通道发出，界面线程既不等待服务也不等待队列。
#[cfg(not(target_os = "linux"))]
fn deliver(alert: Alert) {
    use std::sync::mpsc;
    if cfg!(test) || std::env::var_os("CHAT_DISABLE_DESKTOP_NOTIFICATIONS").is_some() {
        return;
    }
    static WORKER: OnceLock<Option<mpsc::SyncSender<Alert>>> = OnceLock::new();
    if let Some(tx) = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Alert>(LIMIT);
        std::thread::Builder::new()
            .name("chat-notifications".into())
            .spawn(move || {
                #[cfg(target_os = "macos")]
                macos::run(rx);
                #[cfg(not(target_os = "macos"))]
                for alert in rx {
                    if !alert.is_current() {
                        continue;
                    }
                    #[cfg(target_os = "windows")]
                    show_toast(alert);
                    #[cfg(not(target_os = "windows"))]
                    {
                        let body = alert
                            .body
                            .replace('&', "&amp;")
                            .replace('<', "&lt;")
                            .replace('>', "&gt;");
                        let _ = notify_rust::Notification::new()
                            .appname("Chat")
                            .summary(&alert.title)
                            .body(&body)
                            .show();
                    }
                }
            })
            .ok()?;
        Some(tx)
    }) {
        let _ = tx.try_send(alert);
    }
}

#[cfg(target_os = "windows")]
fn show_toast(alert: Alert) {
    use tauri_winrt_notification::Toast;

    let _ = Toast::new(Toast::POWERSHELL_APP_ID)
        .title(&alert.title)
        .text1(&alert.body)
        .on_activated(move |_| {
            if let Some(scope) = alert.scope.upgrade() {
                *scope.lock().unwrap() = Some(WindowAction::Show(None));
            }
            Ok(())
        })
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn notices(preview: bool) -> Notices {
        Notices {
            preferences: Preferences {
                enabled: true,
                preview,
            },
            pending: VecDeque::new(),
            streaming: VecDeque::new(),
            scope: Arc::default(),
        }
    }

    fn message(id: i64) -> Value {
        json!({"id":id,"conversation":3,"from":2,"username":"小林","text":"周五见"})
    }

    fn room(level: i64, until: i64) -> Conversation<'static> {
        Conversation {
            title: "工作群",
            group: true,
            direct: false,
            level,
            mute_until: until,
        }
    }

    #[test]
    fn agent_progress_waits_for_one_final_edit_unless_read() {
        for read in [false, true] {
            let mut n = notices(true);
            let mut msg = message(7);
            msg["username"] = json!("bot@dev");
            msg["text"] = json!("任务 #5 · review · 执行中 · 接续 #1\n\n正在检查");
            n.observe(&Event::Notification("message".into(), msg.clone()), 1, None);
            n.observe(
                &Event::Notification("message_updated".into(), msg.clone()),
                1,
                None,
            );
            assert!(n.pending.is_empty());
            if read {
                n.discard_through(3, 7);
            }
            msg["text"] = json!("检查结束");
            for _ in 0..2 {
                n.observe(
                    &Event::Notification("message_updated".into(), msg.clone()),
                    1,
                    None,
                );
            }
            assert_eq!(n.pending.len(), usize::from(!read));
        }
    }

    #[test]
    fn group_notifications_follow_structured_mentions_and_mute_expiry() {
        let mut n = notices(true);
        let mut msg = message(1);
        msg["text"] = "@所有人".into();
        n.observe(&Event::Notification("message".into(), msg.clone()), 1, None);
        msg["id"] = 2.into();
        msg["mentions"] = json!([{"user":1}]);
        n.observe(&Event::Notification("message".into(), msg.clone()), 1, None);
        msg["id"] = 3.into();
        msg["from"] = 1.into();
        n.observe(&Event::Notification("message".into(), msg), 1, None);
        let mut result = Vec::new();
        n.collect(
            |_| Some(room(1, 0)),
            true,
            Instant::now(),
            50,
            |notice| result.push(notice),
        );
        assert_eq!(result, [("工作群 · 小林".into(), "@所有人".into())]);
        assert!(!room(2, 0).allows(true, 50));
        assert!(!room(2, 51).allows(true, 50));
        assert!(room(2, 50).allows(false, 50));
    }

    #[test]
    fn preview_disabled_keeps_private_data_out_of_pending_and_delivered_notices() {
        let mut n = notices(false);
        n.observe(&Event::Notification("message".into(), message(1)), 1, None);
        assert!(n.pending[0].preview.is_none());
        n.preferences.preview = true;
        n.observe(&Event::Notification("message_updated".into(), json!({
            "id":1,"conversation":3,"from":2,"username":"小林","text":"私密内容","edited_at":10
        })), 1, None);
        let mut result = Vec::new();
        n.collect(
            |_| Some(room(0, 0)),
            true,
            Instant::now(),
            50,
            |notice| result.push(notice),
        );
        assert_eq!(result, [("Chat".into(), "收到新消息".into())]);
    }

    #[test]
    fn active_room_waits_for_visible_read_and_drops_retractions() {
        let mut n = notices(true);
        for id in 1..=3 {
            n.observe(
                &Event::Notification("message".into(), message(id)),
                1,
                Some(3),
            );
        }
        let tick = n.pending[0].queued;
        n.collect(|_| Some(room(0, 0)), true, tick, 0, |_| panic!("过早通知"));
        assert_eq!(n.pending.len(), 3);
        n.discard_through(3, 1);
        n.observe(
            &Event::Notification(
                "message_updated".into(),
                json!({
                    "id":2,"conversation":3,"deleted":true
                }),
            ),
            1,
            Some(3),
        );
        n.observe(&Event::Notification("message_updated".into(), json!({
            "id":3,"conversation":3,"from":2,"username":"小林","text":"改到周六","edited_at":12
        })), 1, Some(3));
        let mut result = Vec::new();
        n.collect(
            |_| Some(room(0, 0)),
            true,
            Instant::now() + READ_GRACE,
            0,
            |notice| result.push(notice),
        );
        assert_eq!(result, [("工作群 · 小林".into(), "改到周六".into())]);
        assert!(n.pending.is_empty());
    }

    #[test]
    fn unknown_rooms_wait_for_pagination_and_disconnect_invalidates_delivery() {
        let mut n = notices(true);
        n.observe(&Event::Notification("message".into(), message(1)), 1, None);
        n.collect(|_| None, false, Instant::now(), 0, |_| panic!("未知会话"));
        assert_eq!(n.pending.len(), 1);
        n.collect(|_| None, true, Instant::now(), 0, |_| panic!("会话已移除"));
        assert!(n.pending.is_empty());
        for id in 1..=100 {
            n.observe(&Event::Notification("message".into(), message(id)), 1, None);
        }
        assert_eq!(n.pending.len(), LIMIT);
        let previous = Arc::downgrade(&n.scope);
        n.observe(&Event::Offline, 1, None);
        assert!(n.pending.is_empty());
        assert!(previous.upgrade().is_none());
    }
}
