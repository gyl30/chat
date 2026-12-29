use chat_client::{MessageRevision, Posting, Readers, Receipt, channel};
use chat_ui_media::thumbnails::{Status, picture};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Instant;

/// 只向界面暴露展示数据。凭据和协议对象留在会话层。
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct State {
    pub background: chat_theme::Background,
    pub tools: crate::ToolPage,
    pub server: String,
    pub recent_accounts: Vec<String>,
    pub username: String,
    #[serde(serialize_with = "serialize_id")]
    pub user: i64,
    pub connecting: bool,
    pub online: bool,
    pub notice: String,
    pub rooms: Vec<Room>,
    pub sidebar: Vec<crate::SidebarRow>,
    #[serde(serialize_with = "serialize_id")]
    pub active: i64,
    pub initial: String,
    pub avatar_index: usize,
    pub subtitle: String,
    pub title: String,
    pub writable: bool,
    pub draft: String,
    pub reply_preview: String,
    pub markdown: bool,
    #[serde(serialize_with = "serialize_ids")]
    pub selected: Vec<i64>,
    pub control_enter: bool,
    pub reduce_motion: bool,
    pub read_only_hint: String,
    pub pin: Option<PinBar>,
    pub owner: bool,
    pub channel: bool,
    pub messages: Vec<Message>,
    /// 当前会话中尚未送达的消息，接在 `messages` 之后显示。
    /// 编号为本地发送编号的相反数，不会与服务端编号重复。
    pub sending: Vec<Message>,
    /// 正在读取当前会话，且还没有可显示的内容。
    pub loading: bool,
    pub channels: Vec<Channel>,
    pub more_history: bool,
    pub more_newer: bool,
    pub can_go_back: bool,
    #[serde(serialize_with = "serialize_id")]
    pub first_unread: i64,
    #[serde(serialize_with = "serialize_id")]
    pub anchor: i64,
    pub anchor_offset: i32,
    pub anchor_revision: u32,
    pub more_channels: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Room {
    pub filtered_out: bool,
    #[serde(skip)]
    pub(crate) hidden: bool,
    #[serde(skip)]
    username: String,
    #[serde(skip)]
    nickname: String,
    #[serde(skip)]
    pub(crate) readers: Readers,
    pub peer_online: bool,
    pub initial: String,
    pub avatar_index: usize,
    pub subtitle: String,
    #[serde(serialize_with = "serialize_id")]
    pub id: i64,
    pub title: String,
    pub preview: String,
    #[serde(skip)]
    full_preview: Option<String>,
    pub time: String,
    pub unread: i64,
    pub unread_label: String,
    #[serde(skip)]
    pub(crate) marked_unread: bool,
    pub channel: bool,
    #[serde(skip)]
    pub(crate) owner: bool,
    #[serde(skip)]
    pub(crate) posting: Posting,
    #[serde(skip)]
    pub(crate) pinned: bool,
    #[serde(skip)]
    pub(crate) notification_level: i64,
    #[serde(skip)]
    pub(crate) mute_until: i64,
    #[serde(skip)]
    pub(crate) folder: i64,
    #[serde(skip)]
    pub(crate) last_id: i64,
    #[serde(skip)]
    pub(crate) manager: bool,
    #[serde(skip)]
    pub(crate) pinned_message: Option<GroupPin>,
    #[serde(skip)]
    pub(crate) speech_role: i64,
    #[serde(skip)]
    pub(crate) announcement: String,
    #[serde(skip)]
    pub(crate) description: String,
    #[serde(skip)]
    pub(crate) group_muted: bool,
    #[serde(skip)]
    pub(crate) join_approval: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Message {
    #[serde(serialize_with = "serialize_id")]
    pub id: i64,
    #[serde(serialize_with = "serialize_id")]
    pub reply_to: i64,
    pub heading: String,
    pub initial: String,
    pub avatar_index: usize,
    pub time: String,
    pub day: String,
    pub attached: bool,
    pub show_avatar: bool,
    #[serde(skip)]
    pub(crate) sender: i64,
    #[serde(skip)]
    pub(crate) sent_at: Option<chrono::DateTime<chrono::Local>>,
    #[serde(skip)]
    pub(crate) author: String,
    #[serde(skip)]
    pub(crate) grouping: Grouping,
    #[serde(skip)]
    pub(crate) revision: MessageRevision,
    pub body: String,
    pub activity: String,
    #[serde(skip)]
    pub(crate) interactions: crate::Activity,
    pub rich: chat_ui_media::rich_text::RichText,
    pub mine: bool,
    #[serde(skip)]
    pub(crate) forwardable: bool,
    #[serde(skip)]
    pub(crate) editable: bool,
    #[serde(skip)]
    pub(crate) quick_reply: bool,
    #[serde(skip)]
    pub(crate) source: Option<String>,
    pub receipt: Option<Receipt>,
    /// 图片消息在正文上方显示图片。网页类界面收到说明文字，空字符串表示就绪。
    #[serde(serialize_with = "serialize_picture")]
    pub picture: Option<Status>,
    /// 图片消息的文件名和说明，`body` 只保留说明。
    #[serde(skip)]
    pub(crate) file: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Grouping {
    #[default]
    Normal,
    Start,
    Isolated,
}

impl Grouping {
    fn of(v: &Value) -> Self {
        if v["deleted"] == true {
            Self::Isolated
        } else if v["reply"].is_object()
            || v["forwarded_from"].as_str().is_some_and(|s| !s.is_empty())
        {
            Self::Start
        } else {
            Self::Normal
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Channel {
    #[serde(serialize_with = "serialize_id")]
    pub id: i64,
    pub title: String,
    pub owner: String,
    #[serde(skip)]
    owner_prefix: &'static str,
    pub count: i64,
    pub detail: String,
    pub subscribed: bool,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Tools,
    Markdown,
    Emoji,
    Insert {
        mention: bool,
        start: usize,
        end: usize,
    },
    Mention,
    Attach,
    Capture,
    PastePicture,
    Search,
    SelectionMenu,
    MessageMenu {
        #[serde(deserialize_with = "deserialize_id")]
        message: i64,
    },
    QuickReply {
        #[serde(deserialize_with = "deserialize_id")]
        message: i64,
    },
    ReplyTo {
        #[serde(deserialize_with = "deserialize_id")]
        message: i64,
    },
    SelectMessage {
        #[serde(deserialize_with = "deserialize_id")]
        message: i64,
        extend: bool,
    },
    OpenPicture {
        #[serde(deserialize_with = "deserialize_id")]
        message: i64,
    },
    ReviewLink {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
        index: usize,
    },
    ToolBack {
        generation: i32,
    },
    ToolClose {
        generation: i32,
    },
    ToolClick {
        generation: i32,
        index: i32,
    },
    ToolZoom {
        generation: i32,
        zoom_in: bool,
    },
    ToolStroke {
        generation: i32,
        points: Vec<[f32; 2]>,
    },
    ToolInput {
        generation: i32,
        index: i32,
        text: String,
    },
    Login {
        server: String,
        username: String,
        password: String,
        confirmation: Option<String>,
    },
    Logout,
    Sidebar {
        key: String,
    },
    SearchKey {
        key: String,
    },
    DropRoom {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
        target: String,
    },
    MoveRoom {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
        #[serde(deserialize_with = "deserialize_id")]
        folder: i64,
    },
    FilterRooms {
        query: String,
    },
    Adjacent {
        previous: bool,
    },
    Open {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
    },
    Edit {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
        text: String,
    },
    Seen {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
        #[serde(deserialize_with = "deserialize_id")]
        message: i64,
    },
    Send {
        text: String,
    },
    History,
    Newer,
    Latest,
    GoBack,
    Escape,
    EditLast,
    Unpin {
        #[serde(deserialize_with = "deserialize_id")]
        message: i64,
    },
    Locate {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
        #[serde(deserialize_with = "deserialize_id")]
        message: i64,
    },
    Viewport {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
        #[serde(deserialize_with = "deserialize_id")]
        top: i64,
        offset: i32,
        bottom: bool,
    },
    Discover {
        query: String,
    },
    MoreChannels,
    Create {
        title: String,
    },
    Subscribe {
        #[serde(deserialize_with = "deserialize_id")]
        id: i64,
    },
    Unsubscribe,
    DeleteChannel,
    Dismiss,
    Refresh,
}

impl From<channel::Channel> for Channel {
    fn from(c: channel::Channel) -> Self {
        let (owner_prefix, owner) = if c.owner_username.is_empty() {
            ("", format!("用户 {}", c.owner))
        } else {
            ("@", c.owner_username)
        };
        let mut row = Self {
            id: c.conversation,
            title: c.title,
            owner,
            owner_prefix,
            subscribed: c.subscribed,
            ..Self::default()
        };
        row.set_count(c.subscriber_count as i64);
        row
    }
}

impl Channel {
    pub(crate) fn set_count(&mut self, count: i64) {
        self.count = count;
        self.detail = format!(
            "{}{} · #{} · {count} 位订阅者",
            self.owner_prefix, self.owner, self.id
        );
    }
}

pub(crate) fn name(v: &Value) -> &str {
    ["remark", "nickname", "username"]
        .iter()
        .filter_map(|k| v[*k].as_str())
        .find(|s| !s.is_empty())
        .unwrap_or("用户")
}

fn body(v: &Value) -> String {
    if v["deleted"] == true {
        "消息已撤回".into()
    } else if let Some(file) = v["attachment"]["filename"].as_str() {
        format!(
            "[附件] {file} {}",
            v["caption"].as_str().unwrap_or_default()
        )
    } else {
        v["text"].as_str().unwrap_or_default().into()
    }
}

fn timestamp(v: &Value) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp_millis(v["timestamp"].as_i64()?)
        .map(|t| t.with_timezone(&chrono::Local))
}

impl State {
    pub fn composer_hint(&self) -> &'static str {
        if self.control_enter {
            "输入消息，Ctrl+Enter 发送"
        } else {
            "输入消息，Enter 发送"
        }
    }

    /// 按显示顺序列出会话中的全部气泡。
    pub fn feed(&self) -> impl Iterator<Item = &Message> + Clone {
        self.messages.iter().chain(&self.sending)
    }

    pub fn visible_rooms(&self) -> impl Iterator<Item = &Room> {
        self.rooms.iter().filter(|room| !room.filtered_out)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PinBar {
    #[serde(serialize_with = "serialize_id")]
    pub message: i64,
    pub summary: String,
    pub can_unpin: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GroupPin {
    pub id: i64,
    pub sender: i64,
    pub author: String,
    pub text: String,
}

impl Room {
    pub(crate) fn filter(&mut self, filter: &chat_client::RoomFilter) {
        let text = self.full_preview.as_deref().unwrap_or(&self.preview);
        self.filtered_out =
            self.hidden || !filter.matches(&[&self.title, &self.username, &self.nickname, text]);
    }

    pub(crate) fn parse(v: &Value) -> Option<Self> {
        let id = v["id"].as_i64()?;
        let access = channel::Access::of(v);
        let channel = access.channel();
        let title = if channel {
            format!("{}  #{id}", name(v))
        } else {
            name(v).into()
        };
        let subtitle = match (access, v["member_count"].as_i64()) {
            (channel::Access::Group, Some(count)) => format!("{count} 位成员"),
            (_, Some(count)) if channel => format!("{} 位订阅者", count.max(1) - 1),
            _ => String::new(),
        };
        let mut room = Self {
            id,
            readers: Readers::of(v),
            peer_online: false,
            username: v["username"].as_str().unwrap_or_default().into(),
            nickname: v["nickname"].as_str().unwrap_or_default().into(),
            initial: chat_theme::initial(name(v)),
            avatar_index: chat_theme::avatar_index(name(v), (v["kind"] != "direct").then_some(id)),
            subtitle,
            channel,
            owner: access == channel::Access::ChannelOwner,
            posting: Posting::for_room(v, Instant::now()),
            pinned: v["pinned"] == true,
            notification_level: v["notification_level"].as_i64().unwrap_or_default(),
            mute_until: v["mute_until"].as_i64().unwrap_or_default(),
            folder: v["folder"].as_i64().unwrap_or_default(),
            manager: access == channel::Access::Group
                && v["speech_role"].as_i64().unwrap_or_default() > 0,
            pinned_message: v["pinned_message"]["id"]
                .as_i64()
                .filter(|&id| id > 0 && access == channel::Access::Group)
                .map(|id| {
                    let pin = &v["pinned_message"];
                    GroupPin {
                        id,
                        sender: pin["from"].as_i64().unwrap_or_default(),
                        author: name(pin).into(),
                        text: pin["text"].as_str().unwrap_or_default().into(),
                    }
                }),
            speech_role: v["speech_role"].as_i64().unwrap_or_default(),
            announcement: v["announcement"].as_str().unwrap_or_default().into(),
            description: v["description"].as_str().unwrap_or_default().into(),
            group_muted: v["group_muted"] == true,
            join_approval: v["join_approval"] == true,
            title,
            ..Self::default()
        };
        room.sync_activity(v);
        room.filtered_out = room.hidden;
        Some(room)
    }

    /// 只更新收发消息和已读会改变的字段。
    pub(crate) fn sync_activity(&mut self, v: &Value) {
        let last = &v["last"];
        self.hidden = v["hidden"] == true;
        self.last_id = last["id"].as_i64().unwrap_or_default();
        self.time =
            chat_theme::conversation::timestamp(last["timestamp"].as_i64().unwrap_or_default());
        let full = chat_client::conversation_preview(last);
        let prefix = chat_client::preview_prefix(&full, 48);
        (self.preview, self.full_preview) = if prefix.len() < full.len() {
            (prefix.to_owned(), Some(full))
        } else {
            (full, None)
        };
        self.unread = v["unread"].as_i64().unwrap_or_default();
        self.marked_unread = v["marked_unread"] == true;
        self.unread_label = chat_theme::conversation::unread_label(self.unread, self.marked_unread);
        if self.unread > 0 && v["unread_mention"] == true {
            self.unread_label.insert_str(0, "@ ");
        }
    }
}

impl Message {
    pub(crate) fn editable_content(v: &Value) -> bool {
        v["content"] == "message"
            && v["deleted"] != true
            && v["attachment"].is_null()
            && v["forwarded_user"].as_i64().unwrap_or_default() == 0
            && v["forwarded_from"].as_str().is_none_or(str::is_empty)
    }

    pub(crate) fn apply_update(&mut self, v: &Value) {
        let revision = MessageRevision::of(v);
        if revision > self.revision {
            self.set_content(v, revision);
        }
    }

    fn set_content(&mut self, v: &Value, revision: MessageRevision) {
        self.revision = revision;
        self.editable = self.mine && Self::editable_content(v);
        self.forwardable = v["content"] == "message" && revision != MessageRevision::Deleted;
        self.quick_reply = self.forwardable
            && !v["attachment"]["media_type"]
                .as_str()
                .is_some_and(|mime| mime.starts_with("image/"));
        if revision == MessageRevision::Deleted {
            self.interactions = Default::default();
            self.activity.clear();
        }
        self.source =
            (v["markdown"] == true && revision != MessageRevision::Deleted).then(|| body(v));
        self.reply_to = v["reply"]["id"]
            .as_i64()
            .filter(|_| v["reply"]["deleted"] != true && revision != MessageRevision::Deleted)
            .unwrap_or_default();
        self.picture = picture(v);
        self.file = self.picture.map(|_| body(v));
        let shown = if self.picture.is_some() {
            v["caption"].as_str().unwrap_or_default().to_owned()
        } else {
            body(v)
        };
        self.rich = chat_ui_media::rich_text::RichText::parse(
            &shown,
            v["markdown"] == true && v["attachment"].is_null() && v["deleted"] != true,
        );
        self.body = self.rich.text();
        self.grouping = Grouping::of(v);
        self.time = self
            .sent_at
            .map(|t| t.format("%H:%M").to_string())
            .unwrap_or_default();
        match revision {
            MessageRevision::Deleted => self.receipt = None,
            MessageRevision::Edited(_) => self.time.insert_str(0, "已编辑 "),
            MessageRevision::Original => {}
        }
    }

    /// 复制和引用时使用的单条消息内容。
    pub(crate) fn summary(&self) -> &str {
        self.file.as_deref().unwrap_or(&self.body)
    }

    pub(crate) fn update_receipt(&mut self, receipts: &chat_client::Receipts) {
        self.receipt = receipts.status(self.id, self.mine, self.grouping == Grouping::Isolated);
    }

    fn follows(&self, previous: &Self) -> bool {
        let (Some(start), Some(end)) = (previous.sent_at, self.sent_at) else {
            return false;
        };
        self.grouping == Grouping::Normal
            && previous.grouping != Grouping::Isolated
            && self.sender == previous.sender
            && start.date_naive() == end.date_naive()
            && (0..=300_000).contains(&(end - start).num_milliseconds())
    }

    pub(crate) fn group(rows: &mut [Self], start: usize, end: usize) {
        let today = chrono::Local::now().date_naive();
        for index in start.saturating_sub(1)..end.min(rows.len()) {
            let previous = index.checked_sub(1).map(|i| &rows[i]);
            let item = &rows[index];
            let attached = previous.is_some_and(|p| item.follows(p));
            let show_avatar = item.grouping != Grouping::Isolated
                && !rows.get(index + 1).is_some_and(|next| next.follows(item));
            let day = item.sent_at.map(|t| t.date_naive());
            let new_day = day != previous.and_then(|p| p.sent_at).map(|t| t.date_naive());
            let item = &mut rows[index];
            item.attached = attached;
            item.show_avatar = show_avatar;
            item.day.clear();
            if new_day && let Some(day) = day {
                item.day = if day == today {
                    "今天".into()
                } else {
                    day.format("%Y 年 %-m 月 %-d 日").to_string()
                };
            }
            item.heading.clear();
            if !item.mine && !attached && item.grouping != Grouping::Isolated {
                item.heading.clone_from(&item.author);
            }
        }
    }

    pub(crate) fn pending(item: &chat_client::Pending, user: i64) -> Option<Self> {
        let text = item.text().map_or_else(|| item.preview(), str::to_owned);
        let markdown = item.text().is_some() && item.params["markdown"] == true;
        let mut message = Self::parse(
            &serde_json::json!({"id":-item.id,"from":user,"text":text,"markdown":markdown}),
            user,
        )?;
        message.time = if item.failure().is_some() {
            "发送失败 · 右键处理"
        } else {
            item.status()
        }
        .into();
        message.receipt = None;
        Some(message)
    }

    pub(crate) fn parse(v: &Value, user: i64) -> Option<Self> {
        if v["hidden"] == true {
            return None;
        }
        let sender = v["from"].as_i64()?;
        let mine = sender == user;
        let mut message = Self {
            id: v["id"].as_i64()?,
            mine,
            sender,
            sent_at: timestamp(v),
            initial: chat_theme::initial(name(v)),
            avatar_index: chat_theme::avatar_index(name(v), None),
            author: name(v).into(),
            ..Self::default()
        };
        message.set_content(v, MessageRevision::of(v));
        message.merge_activity(&crate::Activity::parse(v, user));
        Some(message)
    }
}

// QML 和 WebView 使用双精度数字，界面边界上的 64 位编号始终按十进制字符串传递。
fn serialize_ids<S: serde::Serializer>(ids: &[i64], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(ids.iter().map(i64::to_string))
}

fn serialize_picture<S: serde::Serializer>(
    picture: &Option<Status>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    picture.map(Status::hint).serialize(serializer)
}

pub(crate) fn serialize_id<S: serde::Serializer>(
    id: &i64,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_str(id)
}

fn deserialize_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    String::deserialize(d)?
        .parse()
        .map_err(serde::de::Error::custom)
}

impl Action {
    pub fn at_bytes(self, text: &str, start: usize, end: usize) -> Self {
        let (Some(a), Some(b)) = (text.get(..start), text.get(..end)) else {
            return self;
        };
        self.at_utf16(a.encode_utf16().count(), b.encode_utf16().count())
    }

    pub fn at_chars(self, text: &str, start: usize, end: usize) -> Self {
        let offset = |i| text.chars().take(i).map(char::len_utf16).sum();
        self.at_utf16(offset(start), offset(end))
    }

    fn at_utf16(self, start: usize, end: usize) -> Self {
        match self {
            Self::Emoji | Self::Mention => Self::Insert {
                mention: matches!(self, Self::Mention),
                start,
                end,
            },
            _ => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_colors_follow_the_display_name_for_people_and_the_id_for_groups() {
        let mut room = serde_json::json!({"id": 8, "user": 1, "kind": "direct", "nickname": "Bob", "remark": "Alice Example"});
        let message = serde_json::json!({"id": 9, "from": 1, "nickname": "Alice Example"});
        let direct = Room::parse(&room).unwrap();
        assert_eq!(
            direct.avatar_index,
            Message::parse(&message, 2).unwrap().avatar_index
        );
        room["remark"] = "b".into();
        assert_ne!(
            direct.avatar_index,
            Room::parse(&room).unwrap().avatar_index
        );
        room["kind"] = "group".into();
        let group = Room::parse(&room).unwrap();
        room["remark"] = "新群名".into();
        assert_eq!(group.avatar_index, Room::parse(&room).unwrap().avatar_index);
    }

    #[test]
    fn appended_message_moves_the_group_avatar() {
        let mut rows = vec![];
        for i in 0..3 {
            let value = serde_json::json!({"id":i + 1, "from":1, "username":"作者",
                "timestamp":1_750_000_000_000_i64 + i as i64});
            rows.push(Message::parse(&value, 2).unwrap());
            Message::group(&mut rows, i, i + 2);
            assert!(rows[i].show_avatar);
            assert!(rows[..i].iter().all(|m| !m.show_avatar));
            assert_eq!(rows[i].heading.is_empty(), i != 0);
            assert_eq!(rows[i].day.is_empty(), i != 0);
        }
    }

    #[test]
    fn headers_group_by_sender_time_and_local_date() {
        let mut rows = Vec::new();
        for (i, (sender, hour, min, ms)) in [
            (1, 23, 58, 0),
            (1, 23, 59, 0),
            (1, 0, 0, 0),
            (2, 0, 1, 0),
            (2, 0, 6, 0),
            (2, 0, 11, 1),
        ]
        .into_iter()
        .enumerate()
        {
            let day = if i < 2 { 10 } else { 11 };
            let time = chrono::NaiveDate::from_ymd_opt(2026, 1, day)
                .unwrap()
                .and_hms_milli_opt(hour, min, 0, ms)
                .unwrap()
                .and_local_timezone(chrono::Local)
                .earliest()
                .unwrap();
            rows.push(
                Message::parse(
                    &serde_json::json!({"id":i + 1, "from":sender, "username":"作者",
                "timestamp":time.timestamp_millis()}),
                    2,
                )
                .unwrap(),
            );
        }
        Message::group(&mut rows, 0, 6);
        assert!(rows[0].heading.starts_with("作者"));
        assert!(rows[1].heading.is_empty());
        assert!(rows[2].heading.starts_with("作者"));
        assert!(!rows[0].show_avatar);
        assert!(rows[1].attached && rows[1].show_avatar);
        assert_eq!(rows[1].time, "23:59");
        assert!(rows[1].day.is_empty());
        assert!(!rows[2].day.is_empty());
        assert_eq!(rows[3].time, "00:01");
        assert!(rows[3..].iter().all(|m| m.heading.is_empty()));
        assert!(rows[4].attached);
        assert!(!rows[5].attached);
        assert_eq!(rows[5].time, "00:11");
    }

    #[test]
    fn history_keeps_headers_on_retractions_replies_and_forwards() {
        let mut rows = [
            serde_json::json!({}),
            serde_json::json!({"deleted":true}),
            serde_json::json!({}),
            serde_json::json!({"reply":{"id":1}}),
            serde_json::json!({"forwarded_from":"来源"}),
            serde_json::json!({}),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, mut row)| {
            row["id"] = (id + 1).into();
            row["from"] = 1.into();
            row["timestamp"] = 1700000000000_i64.into();
            Message::parse(&row, 2).unwrap()
        })
        .collect::<Vec<_>>();
        Message::group(&mut rows, 0, 6);
        assert!(rows[..5].iter().all(|m| !m.attached));
        assert!(rows[0].show_avatar && !rows[1].show_avatar);
        assert!(rows[1].heading.is_empty());
        assert!(rows[5].heading.is_empty());
    }

    #[test]
    fn room_id_survives_javascript_roundtrip() {
        let view = serde_json::json!(State {
            active: i64::MAX,
            rooms: vec![Room {
                id: i64::MAX,
                ..Room::default()
            }],
            ..State::default()
        });
        let id = &view["rooms"][0]["id"];
        assert_eq!(id, &view["active"]);
        assert_eq!(id.as_str(), Some("9223372036854775807"));
        let action =
            serde_json::from_value::<Action>(serde_json::json!({"type": "open", "id": id}));
        assert!(matches!(action, Ok(Action::Open { id: i64::MAX })));
    }
}
