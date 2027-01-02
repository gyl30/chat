//! 消息列表中的一行：气泡、头像、日期，以及其中可以点按的部分。
mod attachment;
mod body;
mod bubble;
mod file_row;
mod list;
mod poll;
mod scene;
mod snapshot;

use super::*;
use crate::{
    files::state::{Phase, Playback},
    kit::{Entry, Popup, Spot, icon},
    records::{RecordAction, card::PollCard},
};
pub(crate) use file_row::file_row;
pub(crate) use snapshot::{SnapshotEvent, snapshot};

use chat_client::OutboxState;
use chrono::{DateTime, Datelike, Local, NaiveDate};
use iced::{Rectangle, widget::image::Handle};
use std::{
    borrow::Cow,
    hash::{DefaultHasher, Hash, Hasher},
};

const GROUP_INTERVAL_MS: i64 = 5 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    Message(i64),
    /// 还没有送达的文字、转发或投票。
    Pending(i64),
    /// 还没有送达的附件。
    Upload(i64),
}

/// 指针所在的部分。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Part {
    /// 气泡以外的空白。
    Background,
    Body,
    Avatar,
    /// 引用，参数是被引用的消息。
    Quote(i64),
    Link(String),
    /// 代码块中的代码。
    Code(String),
    CopyCode(String),
    Picture,
    /// 附件的下载、暂停、继续或取消按钮。
    Transfer,
    Voice,
    Reaction(String),
    Option(i64),
    Vote,
    Results,
    /// 答案解析，由列表直接显示。
    Solution(String),
    Bundle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gesture {
    Press,
    Double,
    Context,
}

#[derive(Clone, Debug)]
pub(crate) struct Event {
    pub gesture: Gesture,
    pub target: Target,
    pub part: Part,
    pub spot: Spot,
    /// 这条消息中用指针选中的文字。
    pub selection: String,
}

#[derive(Clone, Debug, PartialEq, Hash)]
enum Receipt {
    Sent,
    Read,
    Waiting,
    Failed(String),
}

struct Hit {
    area: Rectangle,
    part: Part,
    tip: Option<String>,
}

impl Hit {
    fn new(area: Rectangle, part: Part) -> Self {
        Self {
            area,
            part,
            tip: None,
        }
    }
}

/// 画出一行所需的全部内容。
struct Row<'a> {
    target: Target,
    message: Cow<'a, Value>,
    user: i64,
    name: String,
    /// 被引用消息的作者。
    quoted: String,
    outgoing: bool,
    /// 频道消息横贯整个列表，值是它的位置，决定底色。
    channel: Option<usize>,
    /// 群聊中显示对方的名称。
    sender: bool,
    day: Option<String>,
    unread: bool,
    starts: bool,
    ends: bool,
    receipt: Option<Receipt>,
    avatar: Option<Handle>,
    picture: Option<(Option<Handle>, &'static str)>,
    phase: Phase,
    voice: Option<(i64, Vec<u8>)>,
    playback: Playback,
    /// 每种表情回应的成员名称。
    reacted: Vec<String>,
    /// 投票卡片上最近投票者的头像。
    recent: Vec<Option<Handle>>,
    poll: Option<PollCard<'a>>,
    /// 刚复制过的代码。
    copied: Vec<String>,
    /// 正在选择消息时为 Some，值表示这一条是否选中。
    choice: Option<bool>,
    selectable: bool,
    /// 键盘焦点或刚刚定位到的消息。
    outlined: bool,
}

impl Row<'_> {
    /// 内容相同的行沿用上次的排版。
    fn signature(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        self.message.hash(&mut hash);
        self.name.hash(&mut hash);
        self.quoted.hash(&mut hash);
        self.day.hash(&mut hash);
        self.receipt.hash(&mut hash);
        self.reacted.hash(&mut hash);
        self.copied.hash(&mut hash);
        self.channel.hash(&mut hash);
        self.voice.hash(&mut hash);
        self.phase.hash(&mut hash);
        self.playback.hash(&mut hash);
        (
            self.outgoing,
            self.sender,
            self.unread,
            self.starts,
            self.ends,
        )
            .hash(&mut hash);
        (self.choice, self.outlined).hash(&mut hash);
        if let Some(poll) = &self.poll {
            poll.pending.hash(&mut hash);
            for option in &poll.options {
                (option.mark as u8).hash(&mut hash);
            }
        }
        let id = |handle: &Option<Handle>| handle.as_ref().map(Handle::id);
        id(&self.avatar).hash(&mut hash);
        for handle in &self.recent {
            id(handle).hash(&mut hash);
        }
        if let Some((handle, status)) = &self.picture {
            (id(handle), status).hash(&mut hash);
        }
        hash.finish()
    }

    /// 改成频道的样式：不分左右和分组，也不显示阅读状态。
    fn post(&mut self, position: usize) {
        self.channel = Some(position);
        self.outgoing = false;
        self.starts = false;
        self.ends = false;
        self.receipt = self
            .receipt
            .take()
            .filter(|receipt| matches!(receipt, Receipt::Waiting | Receipt::Failed(_)));
    }
}

/// 附件的下载状态，没有下载时为空。
pub(crate) fn transfer_label(phase: &Phase, size: u64) -> String {
    attachment::transfer(phase, size)
}

/// 语音时长，至少一秒。
pub(crate) fn clock_label(duration_ms: i64) -> String {
    attachment::clock(attachment::seconds(duration_ms))
}

fn local_day(message: &Value) -> Option<NaiveDate> {
    DateTime::from_timestamp_millis(number(&message["timestamp"]))
        .filter(|time| time.timestamp_millis() > 0)
        .map(|time| time.with_timezone(&Local).date_naive())
}

fn day_label(day: NaiveDate, today: NaiveDate) -> String {
    if day == today {
        "今天".into()
    } else if Some(day) == today.pred_opt() {
        "昨天".into()
    } else if day.year() == today.year() {
        format!("{}月{}日", day.month(), day.day())
    } else {
        format!("{}年{}月{}日", day.year(), day.month(), day.day())
    }
}

/// 同一人五分钟内连续发送的消息合为一组，组内只有最后一条显示头像。
fn same_group(previous: &Value, current: &Value) -> bool {
    let start = number(&previous["timestamp"]);
    let end = number(&current["timestamp"]);
    previous["from"].is_number()
        && previous["from"] == current["from"]
        && start > 0
        && (start..=start + GROUP_INTERVAL_MS).contains(&end)
        && local_day(previous) == local_day(current)
}

fn waveform(voice: &Value) -> Vec<u8> {
    string(&voice["waveform"])
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

impl App {
    /// 当前会话的消息列表，包括还没有送达的消息。
    pub(super) fn history(&self, access: Access) -> Ui<'_> {
        let mut rows: Vec<Row<'_>> = self
            .timeline
            .messages
            .iter()
            .map(|message| self.sent_row(message, access == Access::Group))
            .chain(self.unsent_rows())
            .collect();
        let today = Local::now().date_naive();
        let mut previous = None;
        for index in 0..rows.len() {
            let day = local_day(&rows[index].message);
            if day != previous
                && let Some(day) = day
            {
                rows[index].day = Some(day_label(day, today));
            }
            previous = day;
            if index > 0
                && !rows[index].unread
                && same_group(&rows[index - 1].message, &rows[index].message)
            {
                rows[index].starts = false;
                rows[index - 1].ends = false;
            }
        }
        if access.channel() {
            for (position, row) in rows.iter_mut().enumerate() {
                row.post(position);
            }
        }
        Element::new(list::List::new(
            self.kit(),
            self.timeline.id,
            rows,
            self.popup.is_some(),
        ))
    }

    fn remark(&self, user: i64) -> Option<&str> {
        let contact = find(items(&self.data.contacts["users"]), user);
        Some(string(&contact["remark"])).filter(|remark| !remark.is_empty())
    }

    fn author<'a>(&'a self, message: &'a Value) -> &'a str {
        self.remark(number(&message["from"]))
            .unwrap_or_else(|| name(message))
    }

    fn participant(&self, user: i64) -> String {
        if user == self.user {
            return "我".into();
        }
        if let Some(remark) = self.remark(user) {
            return remark.into();
        }
        let member = find(&self.data.members, user);
        if self.data.members_room == self.timeline.id && !member.is_null() {
            return name(member).into();
        }
        let sent = self.timeline.messages.iter().find(|m| m["from"] == user);
        sent.map_or_else(|| format!("用户 {user}"), |m| name(m).into())
    }

    fn blank_row<'a>(&self, target: Target, message: Cow<'a, Value>) -> Row<'a> {
        let from = number(&message["from"]);
        Row {
            target,
            user: self.user,
            name: String::new(),
            quoted: self.author(&message["reply"]).to_owned(),
            outgoing: from == self.user,
            channel: None,
            sender: false,
            day: None,
            unread: false,
            starts: true,
            ends: true,
            receipt: None,
            avatar: self.face(from),
            picture: None,
            phase: Phase::Idle,
            voice: None,
            playback: Playback::default(),
            reacted: Vec::new(),
            recent: Vec::new(),
            poll: None,
            copied: Vec::new(),
            choice: self.timeline.choosing().then_some(false),
            selectable: false,
            outlined: false,
            message,
        }
    }

    fn sent_row<'a>(&'a self, message: &'a Value, group: bool) -> Row<'a> {
        let id = number(&message["id"]);
        let deleted = message["deleted"] == true;
        let mut row = self.blank_row(Target::Message(id), Cow::Borrowed(message));
        row.name = self.author(message).into();
        row.sender = group && !row.outgoing;
        row.unread = self.timeline.first_unread == Some(id);
        row.receipt = self
            .timeline
            .receipts
            .status(id, row.outgoing, deleted)
            .map(|receipt| match receipt {
                chat_client::Receipt::Sent => Receipt::Sent,
                chat_client::Receipt::Read => Receipt::Read,
            });
        row.copied = self
            .timeline
            .code_copies
            .iter()
            .filter(|copy| copy.0 == id)
            .map(|copy| copy.1.clone())
            .collect();
        row.outlined = self.timeline.flash == id;
        row.selectable = !deleted;
        if row.choice.is_some() {
            row.choice = Some(self.timeline.selection.contains(&id));
        }
        if message["attachment"].is_object() {
            row.picture = self
                .picture_status(message)
                .map(|status| (self.thumbnail(id), status.hint()));
            row.phase = self.download_phase(id, None);
            let voice = &message["attachment"]["voice"];
            if voice.is_object() {
                row.voice = Some((number(&voice["duration_ms"]), waveform(voice)));
                row.playback = self.playback(id);
            }
        }
        if !deleted && message["poll"].is_object() {
            row.poll = Some(self.poll_card(id, &message["poll"]));
            row.recent = items(&message["poll"]["recent"])
                .iter()
                .map(|person| self.face(number(&person["id"])))
                .collect();
        }
        row.reacted = items(&message["reactions"])
            .iter()
            .map(|reaction| {
                items(&reaction["users"])
                    .iter()
                    .map(|user| self.participant(number(user)))
                    .collect::<Vec<_>>()
                    .join("、")
            })
            .collect();
        row
    }

    /// 还没有送达的消息和附件，按创建时间排列。
    fn unsent_rows(&self) -> Vec<Row<'_>> {
        let room = self.timeline.id;
        // 与送达后使用同一个首字，确认时头像不变。
        let own = self
            .timeline
            .messages
            .iter()
            .rfind(|m| m["from"] == self.user)
            .map_or(self.account.username.as_str(), name);
        let quote = |id: i64| {
            let quoted = find(&self.timeline.messages, id);
            if quoted.is_null() {
                return Value::Null;
            }
            json!({"id":id, "from":quoted["from"], "username":quoted["username"],
                "nickname":quoted["nickname"], "deleted":quoted["deleted"],
                "text":chat_client::conversation_preview(quoted)})
        };
        let mut rows = Vec::new();
        for pending in self
            .pending
            .iter()
            .filter(|p| p.params["conversation"] == room)
        {
            let params = &pending.params;
            let text = pending
                .text()
                .map_or_else(|| pending.preview(), str::to_owned);
            let message = json!({"from":self.user, "timestamp":pending.created, "text":text,
                "content":"message", "markdown":params["markdown"],
                "mention_all":params["mention_all"], "reply":quote(number(&params["reply_to"]))});
            let mut row = self.blank_row(Target::Pending(pending.id), Cow::Owned(message));
            row.receipt = Some(match &pending.state {
                OutboxState::Failed(reason) => Receipt::Failed(reason.clone()),
                _ => Receipt::Waiting,
            });
            rows.push(row);
        }
        for upload in self.outgoing(room) {
            let message = json!({"from":self.user, "timestamp":upload.created,
                "content":"message", "reply":quote(upload.reply_to),
                "caption":upload.caption,
                "attachment":{"filename":upload.name, "size":upload.size}});
            let mut row = self.blank_row(Target::Upload(upload.id), Cow::Owned(message));
            row.receipt = Some(match &upload.phase {
                Phase::Paused { .. } => Receipt::Failed(upload.note.unwrap_or_default()),
                _ => Receipt::Waiting,
            });
            row.picture = upload.picture.map(|picture| (Some(picture), ""));
            row.voice = upload.voice;
            row.phase = upload.phase;
            rows.push(row);
        }
        rows.sort_by_key(|row| number(&row.message["timestamp"]));
        for row in &mut rows {
            row.name = own.into();
        }
        rows
    }

    pub(crate) fn row_event(&mut self, event: Event) -> Task<Action> {
        let id = match event.target {
            Target::Message(id) => id,
            Target::Pending(id) => {
                if event.gesture == Gesture::Context {
                    return self.pending_menu(id, event.spot);
                }
                return Task::none();
            }
            Target::Upload(id) => {
                let uploads = self.outgoing(self.timeline.id);
                let Some(upload) = uploads.iter().find(|upload| upload.id == id) else {
                    return Task::none();
                };
                let action = match event.gesture {
                    Gesture::Press if event.part == Part::Transfer => self.outgoing_action(upload),
                    Gesture::Context => {
                        Some(Popup::at_cursor(event.spot, self.outgoing_menu(upload)))
                    }
                    _ => None,
                };
                return action.map_or_else(Task::none, |action| self.handle(action));
            }
        };
        match event.gesture {
            Gesture::Context => {
                let mut subject = Subject {
                    message: id,
                    selection: event.selection,
                    ..Subject::default()
                };
                match event.part {
                    Part::Link(link) => subject.link = chat_ui_media::rich_text::public_url(&link),
                    Part::Code(code) | Part::CopyCode(code) => subject.code = Some(code),
                    _ => {}
                }
                self.message_menu(subject, event.spot)
            }
            Gesture::Double => self.handle(Action::DoubleClick(id)),
            Gesture::Press => {
                self.timeline.selected = id;
                self.part_pressed(id, event.part)
            }
        }
    }

    fn part_pressed(&mut self, id: i64, part: Part) -> Task<Action> {
        let room = self.timeline.id;
        let message = find(&self.timeline.messages, id);
        let action = match part {
            Part::Avatar => Action::Show(Dialog::User(number(&message["from"]))),
            Part::Quote(target) => Action::Open(room, Some(target)),
            Part::Link(url) => {
                if let Some(command) = chat_ui_media::rich_text::task_command(&url) {
                    if !self.can_post_to(room)
                        || ((command.starts_with("/approve ")
                            || command.starts_with("/reject ")
                            || command.starts_with("/merge "))
                            && (!self.bot_chat() || message["from"] == self.user))
                        || message["deleted"] == true
                        || message["markdown"] != true
                    {
                        return Task::none();
                    }
                    Action::Ask(Confirm::new(
                        "发送任务指令",
                        format!("在当前会话回复 {command}？"),
                        "发送",
                        Action::Chat(ChatAction::TaskReply {
                            room,
                            id,
                            source: string(&message["text"]).to_owned(),
                            url,
                        }),
                    ))
                } else {
                    Action::Link(url)
                }
            }
            Part::CopyCode(code) => Action::Chat(ChatAction::CopyCode(id, code)),
            Part::Picture => Action::Files(files::FileAction::Preview(id, None)),
            Part::Transfer if self.download_phase(id, None) == Phase::Idle => {
                Action::Files(files::FileAction::Download(id, None))
            }
            Part::Transfer => Action::Files(files::FileAction::Activate(id, None)),
            Part::Voice => Action::Media(media::MediaAction::Play(id)),
            Part::Reaction(emoji) => {
                let own = items(&message["reactions"])
                    .iter()
                    .filter(|reaction| items(&reaction["users"]).contains(&self.user.into()))
                    .any(|reaction| reaction["emoji"] == *emoji);
                let emoji = if own { String::new() } else { emoji };
                Action::Call(
                    "set_message_reaction",
                    json!({"conversation":room,"message":id,"emoji":emoji}),
                )
            }
            Part::Option(position) => Action::Record(RecordAction::Choose(id, position)),
            Part::Vote => Action::Record(RecordAction::Submit(id)),
            Part::Results | Part::Bundle => Action::Record(RecordAction::Open(id)),
            Part::Background | Part::Body | Part::Code(_) | Part::Solution(_) => {
                return Task::none();
            }
        };
        self.handle(action)
    }

    fn pending_menu(&mut self, id: i64, spot: Spot) -> Task<Action> {
        let Some(pending) = self.pending.iter().find(|pending| pending.id == id) else {
            return Task::none();
        };
        let text = pending
            .text()
            .map_or_else(|| pending.preview(), str::to_owned);
        let mut entries = vec![Entry::plain("复制", Action::Chat(ChatAction::Copy(text)))];
        if self.can_retry_pending(pending) {
            entries.push(Entry::new(icon!("send"), "重新发送", Action::Retry(id)));
        }
        if pending.removable() {
            let remove = Entry::new(icon!("trash"), "删除待发消息", Action::Remove(id));
            entries.push(remove.danger());
        }
        self.handle(Popup::at_cursor(spot, entries))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u32, minute: u32) -> i64 {
        use chrono::TimeZone;
        let time = Local.with_ymd_and_hms(2026, 7, 14, hour, minute, 0);
        time.unwrap().timestamp_millis()
    }

    #[test]
    fn a_group_needs_one_sender_one_day_and_five_minutes() {
        let first = json!({"from":7, "timestamp":at(12, 0)});
        let next = json!({"from":7, "timestamp":at(12, 5), "deleted":true, "reply":{"id":1}});
        assert!(same_group(&first, &next));
        assert!(!same_group(&next, &first));
        assert!(!same_group(
            &first,
            &json!({"from":8, "timestamp":at(12, 1)})
        ));
        assert!(!same_group(
            &first,
            &json!({"from":7, "timestamp":at(12, 6)})
        ));
        let evening = json!({"from":7, "timestamp":at(23, 59)});
        let morning = json!({"from":7, "timestamp":at(23, 59) + 120_000});
        assert!(!same_group(&evening, &morning));
    }

    #[test]
    fn days_are_named_relative_to_today() {
        let day = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
        let today = day(2026, 1, 1);
        assert_eq!(day_label(today, today), "今天");
        assert_eq!(day_label(day(2025, 12, 31), today), "昨天");
        assert_eq!(day_label(day(2026, 3, 5), today), "3月5日");
        assert_eq!(day_label(day(2025, 3, 5), today), "2025年3月5日");
    }

    #[test]
    fn the_layout_is_reused_until_the_content_changes() {
        let mut app = App {
            user: 7,
            ..App::default()
        };
        let message = json!({"id":3, "from":8, "text":"甲", "timestamp":at(12, 0)});
        let before = app.sent_row(&message, true).signature();
        assert_eq!(app.sent_row(&message, true).signature(), before);
        app.timeline.selection.insert(3);
        assert_ne!(app.sent_row(&message, true).signature(), before);
        app.timeline.selection.clear();
        let edited = json!({"id":3, "from":8, "text":"乙", "timestamp":at(12, 0)});
        assert_ne!(app.sent_row(&edited, true).signature(), before);
    }
}
