//! 消息的右键菜单。
use super::*;
use crate::kit::{Entry, Popup, Spot, icon};

const REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🎉"];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Menu {
    #[default]
    Closed,
    Edit,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bookmark {
    #[default]
    Unavailable,
    Loading,
    Known(bool),
}

/// 菜单所针对的消息，以及点按处的内容。
#[derive(Clone, Debug, Default)]
pub(crate) struct Subject {
    pub message: i64,
    pub link: Option<String>,
    pub code: Option<String>,
    /// 用指针选中的文字。
    pub selection: String,
}

impl Menu {
    pub(crate) fn dismiss_on(&mut self, action: &Action) {
        // 切换窗口不是放弃编辑，未保存的修改须保留。
        if *self == Self::Edit && matches!(action, Action::Focus(false)) {
            return;
        }
        if matches!(
            action,
            Action::Search(_)
                | Action::ToggleSelection(_)
                | Action::Context(_)
                | Action::Show(_)
                | Action::StartCapture
                | Action::Media(media::MediaAction::Record)
                | Action::Files(
                    files::FileAction::Pick
                        | files::FileAction::Paste
                        | files::FileAction::Download(_, _)
                        | files::FileAction::Drop(_)
                )
                | Action::Format
                | Action::MentionAll
                | Action::Edit(_)
                | Action::Send
                | Action::Reply(_)
                | Action::Copy(_)
                | Action::Call(_, _)
                | Action::Unpin { .. }
                | Action::Confirm(_, _, _)
                | Action::Focus(false)
        ) {
            *self = Self::Closed;
        }
    }
}

/// 去掉开头、结尾和连续的分隔线。
fn tidy(entries: Vec<Vec<Entry>>) -> Vec<Entry> {
    let mut result = Vec::new();
    for section in entries.into_iter().filter(|section| !section.is_empty()) {
        if !result.is_empty() {
            result.push(Entry::separator());
        }
        result.extend(section);
    }
    result
}

impl App {
    pub(crate) fn toggle_menu(&mut self, menu: Menu) -> Task<Action> {
        if !self.in_chat() || (menu == Menu::Edit && self.timeline.selected == 0) {
            return Task::none();
        }
        self.timeline.menu = if menu == self.timeline.menu {
            Menu::Closed
        } else {
            menu
        };
        if self.timeline.menu == Menu::Edit {
            let message = find(&self.timeline.messages, self.timeline.selected);
            self.timeline.edit = EditDraft::new(message);
            return operation::focus("edit-message");
        }
        Task::none()
    }

    /// 键盘打开菜单时没有指针位置，菜单出现在聊天区中间。
    pub(crate) fn chat_centre(&self) -> Spot {
        let cursor = iced::Point::new(
            self.window.width - self.chat_width() / 2.,
            self.window.height / 2.,
        );
        Spot {
            bounds: iced::Rectangle::new(cursor, iced::Size::ZERO),
            cursor,
        }
    }

    pub(crate) fn message_menu(&mut self, subject: Subject, spot: Spot) -> Task<Action> {
        if !self.in_chat() {
            return Task::none();
        }
        if self.timeline.choosing() {
            return self.handle(Popup::at_cursor(spot, self.selection_entries()));
        }
        let message = find(&self.timeline.messages, subject.message);
        if message.is_null() || message["deleted"] == true {
            return Task::none();
        }
        self.timeline.selected = subject.message;
        self.timeline.subject = Some(subject);
        self.query_bookmark();
        let entries = self.message_entries();
        if entries.is_empty() {
            return Task::none();
        }
        self.handle(Popup::at_cursor(spot, entries))
    }

    pub(crate) fn query_bookmark(&mut self) {
        let Some(subject) = &self.timeline.subject else {
            return;
        };
        let params = json!({"message":subject.message});
        self.timeline.bookmark =
            if self.connected && self.submit(Command::Call("get_message_bookmark", params)) {
                self.pending_bookmark_queries += 1;
                Bookmark::Loading
            } else {
                Bookmark::Unavailable
            };
    }

    pub(crate) fn finish_bookmark_query(&mut self, message: i64, saved: Option<bool>) {
        // 同一连接串行处理请求。菜单重开或其他设备修改收藏后，只启用最近一次查询的操作。
        self.pending_bookmark_queries = self.pending_bookmark_queries.saturating_sub(1);
        if self.pending_bookmark_queries == 0
            && let Some(subject) = &self.timeline.subject
            && (message == 0 || message == subject.message)
        {
            self.timeline.bookmark = saved.map_or(Bookmark::Unavailable, Bookmark::Known);
            self.sync_message_menu();
        }
    }

    /// 消息、权限或连接变化后更新打开的菜单和已读成员，消息已不在时关闭。
    pub(crate) fn sync_message_menu(&mut self) {
        if self.viewed_message().is_some_and(|viewed| {
            self.timeline.messages.is_empty()
                || find(&self.timeline.messages, viewed)["deleted"] == true
        }) {
            self.dialogs.retain(|dialog| *dialog != Dialog::Preview);
        }
        let messages = &self.timeline.messages;
        self.timeline.selection.retain(|&id| {
            let message = find(messages, id);
            !message.is_null() && message["deleted"] != true
        });
        let gone = |id| {
            let message = find(messages, id);
            message.is_null() || message["deleted"] == true
        };
        if gone(self.timeline.selected) {
            self.timeline.selected = 0;
            self.timeline.menu = Menu::Closed;
        }
        if let Some(&Dialog::Readers(id)) = self.dialog()
            && !self.can_show_readers(find(&self.timeline.messages, id))
        {
            self.pop_dialog();
        }
        let Some(subject) = &self.timeline.subject else {
            return;
        };
        let entries = if find(&self.timeline.messages, subject.message)["deleted"] == true
            || find(&self.timeline.messages, subject.message).is_null()
        {
            Vec::new()
        } else {
            self.message_entries()
        };
        if entries.is_empty() {
            self.popup = None;
            self.timeline.subject = None;
        } else if let Some(popup) = &mut self.popup {
            popup.replace(entries);
        }
    }

    fn message_entries(&self) -> Vec<Entry> {
        let Some(subject) = &self.timeline.subject else {
            return Vec::new();
        };
        let mid = subject.message;
        let m = find(&self.timeline.messages, mid);
        let writable = self.can_post_to(self.timeline.id);
        let ordinary = m["content"] == "message";
        let mut first = Vec::new();
        if writable {
            first.push(Entry::new(icon!("reply"), "回复", Action::Reply(mid)));
        }
        if self.editable(m) {
            first.push(Entry::new(
                icon!("edit"),
                "编辑",
                Action::Chat(ChatAction::Edit(mid)),
            ));
        }
        let text = selection::copied_text(m);
        if !text.is_empty() {
            first.push(copy("复制", text));
        }
        if !subject.selection.is_empty() {
            first.push(copy("复制选中文字", subject.selection.clone()));
        }
        if !self.connected {
            return first;
        }
        if ordinary {
            first.push(Entry::new(
                icon!("forward"),
                "转发",
                Action::Show(Dialog::Forward(vec![mid])),
            ));
        }
        first.extend(self.reaction_entry(m, writable));
        let mut content = self.content_entries(m, subject);
        content.extend(self.record_entries(m));
        let mut last = Vec::new();
        if m["from"] == self.user {
            let params = json!({"conversation":self.timeline.id,"message":mid});
            let confirm = Confirm::new(
                "撤回消息",
                "撤回后，所有成员的聊天记录都将显示撤回提示。",
                "撤回消息",
                Action::Call("delete_message", params),
            );
            last.push(Entry::new(icon!("trash"), "撤回消息", Action::Ask(confirm)).danger());
        }
        tidy(vec![first, content, self.management_entries(m), last])
    }

    fn reaction_entry(&self, m: &Value, writable: bool) -> Option<Entry> {
        let own = items(&m["reactions"])
            .iter()
            .find(|reaction| items(&reaction["users"]).contains(&self.user.into()))
            .map(|reaction| string(&reaction["emoji"]))
            .unwrap_or_default();
        let react = |emoji: &str| {
            let params = json!({
                "conversation":self.timeline.id, "message":m["id"], "emoji":emoji
            });
            Action::Call("set_message_reaction", params)
        };
        if !writable {
            return (!own.is_empty()).then(|| Entry::plain("取消表情回应", react("")));
        }
        let choices = REACTIONS.map(|emoji| {
            let chosen = emoji == own;
            Entry::plain(emoji, react(if chosen { "" } else { emoji })).checked(chosen)
        });
        Some(Entry::submenu("表情回应", choices.into()).icon(icon!("emoji")))
    }

    fn content_entries(&self, m: &Value, subject: &Subject) -> Vec<Entry> {
        let mid = subject.message;
        let mut entries = Vec::new();
        if m["reply"]["deleted"] != true
            && let Some(quoted) = m["reply"]["id"].as_i64().filter(|&id| id > 0)
        {
            entries.push(Entry::new(
                icon!("reply"),
                "查看被回复的消息",
                Action::Open(self.timeline.id, Some(quoted)),
            ));
        }
        if let Some(code) = &subject.code {
            entries.push(copy("复制代码", code.clone()));
        }
        if let Some(link) = &subject.link {
            entries.push(Entry::new(
                icon!("link"),
                "打开链接",
                Action::Link(link.clone()),
            ));
            entries.push(copy("复制链接", link.clone()));
        }
        if m["attachment"].is_object() {
            entries.push(Entry::new(
                icon!("download"),
                "下载文件",
                Action::Files(files::FileAction::Download(mid, None)),
            ));
            entries.extend(self.download_menu(chat_client::DownloadSource {
                conversation: self.timeline.id,
                message: mid,
                item: None,
            }));
        }
        if string(&m["attachment"]["media_type"]).starts_with("image/") {
            entries.push(Entry::new(
                icon!("image"),
                "查看图片",
                Action::Files(files::FileAction::Preview(mid, None)),
            ));
        }
        entries
    }

    fn record_entries(&self, m: &Value) -> Vec<Entry> {
        use records::RecordAction;
        let mid = number(&m["id"]);
        let open = Action::Record(RecordAction::Open(mid));
        if m["content"] != "poll" {
            let bundle = m["content"] != "message";
            return Vec::from_iter(bundle.then(|| Entry::plain("查看聊天记录", open)));
        }
        let allowed = self.poll_menu(m);
        let mut entries = Vec::new();
        if allowed.retract {
            let retract = Action::Record(RecordAction::Retract(mid));
            entries.push(Entry::new(icon!("back"), "撤回投票", retract));
        }
        if allowed.finish {
            let finish = Action::Record(RecordAction::Finish(mid));
            entries.push(Entry::new(icon!("poll"), "结束投票", finish));
        }
        if allowed.results {
            entries.push(Entry::plain("查看结果", open));
        }
        entries
    }

    fn management_entries(&self, m: &Value) -> Vec<Entry> {
        let mid = number(&m["id"]);
        let room = self.timeline.id;
        let (label, saved) = match self.timeline.bookmark {
            Bookmark::Loading => ("正在查询收藏状态…", None),
            Bookmark::Unavailable => ("无法查询收藏状态", None),
            Bookmark::Known(true) => ("取消收藏", Some(true)),
            Bookmark::Known(false) => ("收藏", Some(false)),
        };
        let params = json!({"message":mid,"bookmarked":saved == Some(false)});
        let bookmark = Action::Call("set_message_bookmark", params);
        let mut entries =
            vec![Entry::new(icon!("bookmark"), label, bookmark).enabled(saved.is_some())];
        if self.can_manage_group() {
            let pinned = self.conversation()["pinned_message"]["id"] == mid;
            entries.push(if pinned {
                let unpin = Action::Unpin { room, message: mid };
                Entry::new(icon!("pin"), "取消置顶消息", unpin)
            } else {
                let params = json!({"conversation":room,"message":mid});
                let pin = Action::Call("pin_group_message", params);
                Entry::new(icon!("pin"), "置顶消息", pin)
            });
        }
        entries.push(Entry::new(
            icon!("select"),
            "选择消息",
            Action::ToggleSelection(mid),
        ));
        if self.can_show_readers(m) {
            entries.push(Entry::new(
                icon!("contacts"),
                "已读成员",
                Action::Show(Dialog::Readers(mid)),
            ));
        }
        entries
    }
}

fn copy(label: &str, text: String) -> Entry {
    Entry::new(icon!("copy"), label, Action::Chat(ChatAction::Copy(text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(app: &App) -> Vec<&str> {
        app.popup
            .as_ref()
            .map(|popup| popup.labels().collect())
            .unwrap_or_default()
    }

    #[test]
    fn edit_last_ignores_withdrawn_rows_but_never_skips_an_ineligible_sent_message() {
        let mut app = App {
            user: 2,
            connected: true,
            ..Default::default()
        };
        app.timeline.id = 9;
        app.data.conversations = vec![json!({"id":9, "kind":"group"})];
        app.timeline.messages = vec![
            json!({"id":1,"from":2,"content":"message","text":"可编辑"}),
            json!({"id":2,"from":2,"deleted":true}),
            json!({"id":3,"from":1,"content":"message","text":"收到"}),
        ];
        let _ = app.update(Action::EditLast);
        assert_eq!(app.timeline.menu, Menu::Edit);
        assert_eq!(app.timeline.edit.text, "可编辑");
        let _ = app.update(Action::Escape);
        let _ = app.update(Action::Escape);
        app.timeline
            .messages
            .push(json!({"id":4,"from":2,"content":"message","forwarded_user":3}));
        let _ = app.update(Action::EditLast);
        assert_eq!(app.timeline.menu, Menu::Closed);
        assert_eq!(app.timeline.selected, 0);
    }

    #[test]
    fn escape_first_clears_selection_and_reply_then_keeps_draft_and_reading_position() {
        let mut app = App {
            user: 2,
            connected: true,
            ..Default::default()
        };
        app.timeline.id = 9;
        app.data.conversations = vec![json!({"id":9,"kind":"group"})];
        app.timeline.messages = vec![json!({"id":3})];
        app.timeline.scrolled_up = true;
        app.timeline.top = Some(reading::Position { id: 3, offset: 8.0 });
        let _ = app.update(Action::Compose("明天见".into()));
        let _ = app.update(Action::Reply(3));
        let _ = app.update(Action::ToggleSelection(3));
        let _ = app.update(Action::Escape);
        assert!(app.timeline.selection.is_empty());
        assert_eq!(app.drafts[&9].reply_to, 3);
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.id, 9);
        assert_eq!(app.drafts[&9].reply_to, 0);
        let draft = app.drafts[&9].clone();
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.id, 0);
        assert_eq!(app.drafts[&9], draft);
        let _ = app.update(Action::Open(9, None));
        assert_eq!(app.editor.text(), "明天见");
        assert_eq!(app.timeline.restore.unwrap().id, 3);
        app.data.conversations[0] = json!({"id":9,"kind":"channel","speech_role":0});
        app.drafts.clear();
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.id, 0);
        assert!(app.drafts.is_empty());
    }

    #[test]
    fn readers_are_only_available_for_my_current_group_message() {
        let mut app = App {
            user: 1,
            connected: true,
            ..Default::default()
        };
        app.data.conversations = vec![json!({"id":7,"kind":"group"})];
        app.timeline.id = 7;
        app.timeline.messages = vec![
            json!({"id":10,"from":1,"conversation":7}),
            json!({"id":11,"from":2,"conversation":7}),
        ];
        app.data.members = vec![json!({"id":2,"joined_message_id":0})];
        let offered = |app: &mut App, id| {
            app.popup = None;
            let _ = app.update(Action::Context(id));
            labels(app).contains(&"已读成员")
        };
        assert!(!offered(&mut app, 10));
        app.data.members_room = 7;
        assert!(!offered(&mut app, 11));
        assert!(offered(&mut app, 10));
        for kind in ["direct", "channel"] {
            app.data.conversations[0]["kind"] = kind.into();
            assert!(!offered(&mut app, 10));
        }
        app.data.conversations[0]["kind"] = "group".into();
        app.popup = None;
        let _ = app.update(Action::Show(Dialog::Readers(10)));
        assert_eq!(app.dialog(), Some(&Dialog::Readers(10)));
        let _ = app.update(Action::Events(vec![Event::Notification(
            "message_updated".into(),
            json!({"id":10,"conversation":7,"deleted":true}),
        )]));
        assert_eq!(app.dialog(), None);
    }

    #[test]
    fn the_menu_follows_the_connection_and_closes_with_its_message() {
        let mut app = App {
            user: 1,
            connected: true,
            ..Default::default()
        };
        app.data.conversations = vec![json!({"id":7,"kind":"group"})];
        app.timeline.id = 7;
        app.timeline.messages = vec![
            json!({"id":10,"from":1,"conversation":7,"text":"原文","content":"message"}),
            json!({"id":11,"deleted":true}),
        ];
        for id in [11, 12] {
            let _ = app.update(Action::Context(id));
            assert!(app.popup.is_none());
        }
        let _ = app.update(Action::Context(10));
        let shown = labels(&app);
        assert_eq!(shown[..4], ["回复", "编辑", "复制", "转发"]);
        assert_eq!(shown.last(), Some(&"撤回消息"));
        let _ = app.update(Action::Events(vec![Event::Offline]));
        assert_eq!(labels(&app), ["复制"]);
        let _ = app.update(Action::Events(vec![Event::Notification(
            "message_updated".into(),
            json!({"id":10,"conversation":7,"deleted":true}),
        )]));
        assert!(app.popup.is_none() && app.timeline.subject.is_none());
    }
}
