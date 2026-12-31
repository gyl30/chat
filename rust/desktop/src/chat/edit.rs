use super::*;
use crate::kit::{Look, Size};
use chat_client::MessageRevision;
use iced::widget::{
    column,
    text_editor::{self, Content},
};

const REMOVED: &str = "此消息已不在当前可访问的会话中，无法保存。";
const RETRACTED: &str = "此消息已撤回，无法保存。";
pub(crate) const CLEARED: &str = "聊天记录已清空，无法保存此消息。";

/// 编辑消息弹窗的内容。
#[derive(Default)]
pub(crate) struct EditDraft {
    message: i64,
    /// 消息不在已显示的部分时保存取回的内容。
    fetched: Value,
    pub text: Content,
    original: String,
    revision: MessageRevision,
    /// 最近一次保存没有成功的原因。
    pub notice: &'static str,
    /// 消息已经不能保存。
    pub gone: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum EditAction {
    /// 编辑自己最近的一条消息。
    Last,
    /// 从最新一页往前找到的消息。
    Found(i64, Result<Value, String>),
    Open(i64),
    Change(text_editor::Action),
    Save,
    /// 确认覆盖其他设备上的修改。
    Overwrite,
}

impl App {
    pub(super) fn editable(&self, m: &Value) -> bool {
        self.can_post_to(self.timeline.id)
            && m["from"] == self.user
            && m["deleted"] != true
            && m["content"] == "message"
            && m["attachment"].is_null()
            && string(&m["forwarded_from"]).is_empty()
            && number(&m["forwarded_user"]) == 0
    }

    pub(crate) fn edit_update(&mut self, action: EditAction) -> Task<Action> {
        match action {
            // 后面的消息还没有取回时另外查询，不改变正在阅读的位置。
            EditAction::Last if self.timeline.has_newer => return self.find_latest(None),
            EditAction::Last => {
                if let Some(message) = self.latest_own(&self.timeline.messages).cloned() {
                    return self.edit_latest(message);
                }
            }
            // 查询期间读者已经输入内容，不再打断。
            EditAction::Found(room, Ok(page)) if room == self.timeline.id && self.idle_draft() => {
                let rows = items(&page["messages"]);
                if let Some(message) = self.latest_own(rows).cloned() {
                    return self.edit_latest(message);
                }
                let loaded = self
                    .timeline
                    .messages
                    .last()
                    .map_or(0, |m| number(&m["id"]));
                let first = rows.first().map_or(0, |m| number(&m["id"]));
                if first > loaded && page["has_more"] == true {
                    return self.find_latest(Some(first));
                }
                if let Some(message) = self.latest_own(&self.timeline.messages).cloned() {
                    return self.edit_latest(message);
                }
            }
            EditAction::Found(room, Err(reason)) if room == self.timeline.id => {
                self.timeline.status = reason;
            }
            EditAction::Found(..) => {}
            EditAction::Open(id) => {
                let message = find(&self.timeline.messages, id).clone();
                return self.open_edit(message);
            }
            EditAction::Change(change) => self.editing.text.perform(change),
            EditAction::Save => return self.save_edit(false),
            EditAction::Overwrite => return self.save_edit(true),
        }
        Task::none()
    }

    fn latest_own<'a>(&self, rows: &'a [Value]) -> Option<&'a Value> {
        let own = |m: &&Value| m["from"] == self.user && m["deleted"] != true;
        rows.iter().rev().find(own)
    }

    fn find_latest(&mut self, before: Option<i64>) -> Task<Action> {
        let room = self.timeline.id;
        let mut params = json!({"conversation":room});
        if let Some(before) = before {
            params["before"] = before.into();
        }
        self.request("get_messages", params, move |result| {
            Action::Chat(ChatAction::Edit(EditAction::Found(room, result)))
        })
    }

    fn edit_latest(&mut self, message: Value) -> Task<Action> {
        if self.in_chat() && self.timeline.selection.is_empty() {
            return self.open_edit(message);
        }
        Task::none()
    }

    fn open_edit(&mut self, message: Value) -> Task<Action> {
        if !self.editable(&message) {
            return Task::none();
        }
        let id = number(&message["id"]);
        let original = string(&message["text"]).to_owned();
        self.editing = EditDraft {
            message: id,
            text: Content::with_text(&original),
            original,
            revision: MessageRevision::of(&message),
            fetched: message,
            ..EditDraft::default()
        };
        self.push_dialog(Dialog::EditMessage(id));
        operation::focus("edit-message")
    }

    /// 正在编辑的消息的最新内容。
    fn edited(&self) -> &Value {
        let shown = find(&self.timeline.messages, self.editing.message);
        if shown.is_null() {
            &self.editing.fetched
        } else {
            shown
        }
    }

    /// 正在编辑的消息没有显示时，也要跟上其他设备的修改和撤回。
    pub(crate) fn refresh_edit(&mut self, update: &Value) {
        if let (Some(message), Some(update)) =
            (self.editing.fetched.as_object_mut(), update.as_object())
            && message["id"] == update["id"]
        {
            message.extend(update.clone());
        }
    }

    fn save_edit(&mut self, overwrite: bool) -> Task<Action> {
        if self.editing.gone || self.dialog() != Some(&Dialog::EditMessage(self.editing.message)) {
            return Task::none();
        }
        let text = self.editing.text.text();
        if text == self.editing.original {
            self.pop_dialog();
            return Task::none();
        }
        let room = self.timeline.id;
        self.editing.notice = if !self.may_send(room) {
            "当前会话不允许编辑消息。"
        } else if !self.connected {
            "连接已断开，恢复后可重新保存。"
        } else if text.is_empty() {
            "消息内容不能为空。"
        } else {
            ""
        };
        if !self.editing.notice.is_empty() {
            return Task::none();
        }
        let id = self.editing.message;
        let message = self.edited();
        let changed = !message.is_null()
            && (MessageRevision::of(message) != self.editing.revision
                || message["text"] != self.editing.original);
        if changed && !overwrite {
            let mut confirm = Confirm::new(
                "确认覆盖消息",
                "此消息已在其他设备上修改。继续保存将覆盖最新内容。",
                "继续保存",
                Action::Chat(ChatAction::Edit(EditAction::Overwrite)),
            );
            confirm.cancel = "返回编辑".into();
            self.push_dialog(Dialog::Confirm(confirm));
            return Task::none();
        }
        let params = json!({"conversation":room,"message":id,"text":text});
        if self.submit(Command::Call("edit_message", params)) {
            self.pop_dialog();
        }
        Task::none()
    }

    /// 消息不能再保存时保留弹窗和已经输入的内容，只说明原因。
    pub(crate) fn lose_edit(&mut self, reason: &'static str) {
        let dialog = Dialog::EditMessage(self.editing.message);
        if let Some(index) = self.dialogs.iter().position(|open| *open == dialog) {
            self.dialogs.truncate(index + 1);
            self.editing.notice = reason;
            self.editing.gone = true;
        }
    }

    pub(crate) fn sync_edit(&mut self) {
        if self.edited()["deleted"] == true {
            self.lose_edit(RETRACTED);
        }
    }

    /// 会话关闭时其他弹窗随之关闭，正在编辑的内容仍可复制。
    pub(crate) fn close_room_dialogs(&mut self) {
        self.lose_edit(REMOVED);
        let editing = Dialog::EditMessage(self.editing.message);
        let kept = self.dialogs.contains(&editing);
        self.close_dialogs();
        if kept {
            self.push_dialog(editing);
        }
    }

    pub(crate) fn edit_dialog(&self) -> Ui<'_> {
        let kit = self.kit();
        let draft = &self.editing;
        let save = kit.button("保存", Look::Primary).on_press_maybe(
            (!draft.gone).then_some(Action::Chat(ChatAction::Edit(EditAction::Save))),
        );
        let close = kit.button("关闭", Look::Plain).on_press(Action::Close);
        let notice = (!draft.notice.is_empty()).then(|| kit.text(draft.notice, Size::Body));
        let height = f32::from(kit.metrics().compose.edit_min_height);
        let body = column![
            kit.text("消息内容", Size::Body),
            kit.area("", &draft.text, height, |editor| {
                editor
                    .id("edit-message")
                    .on_action(|change| Action::Chat(ChatAction::Edit(EditAction::Change(change))))
            })
        ]
        .push(notice)
        .push(kit.choices([save, close]));
        kit.dialog(
            "编辑消息",
            kit.metrics().dialog.narrow_width,
            kit.dialog_body(body),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::text_editor::{Action as Change, Edit};
    use tokio::sync::mpsc::Receiver;

    fn editing() -> (App, Receiver<Command>) {
        let (sender, commands) = tokio::sync::mpsc::channel(64);
        let mut app = App {
            user: 2,
            connected: true,
            focused: true,
            client: Some(Client::from_parts(sender, "/dev/null".into())),
            ..Default::default()
        };
        app.data.conversations = vec![json!({"id":9,"kind":"group"})];
        app.timeline.id = 9;
        app.timeline.messages = vec![
            json!({"conversation":9,"id":1,"from":2,"content":"message","edited_at":1,"text":"原文"}),
        ];
        let _ = app.update(Action::Compose("新消息草稿".into()));
        let _ = app.update(Action::Chat(ChatAction::Edit(EditAction::Last)));
        (app, commands)
    }

    fn append(app: &mut App, text: &str) {
        let change = Change::Edit(Edit::Paste(std::sync::Arc::new(text.to_owned())));
        let _ = app.update(Action::Chat(ChatAction::Edit(EditAction::Change(change))));
    }

    fn save(app: &mut App) {
        let _ = app.update(Action::Chat(ChatAction::Edit(EditAction::Save)));
    }

    fn notify(app: &mut App, kind: &str, value: Value) {
        let event = Event::Notification(kind.into(), value);
        let _ = app.update(Action::Events(vec![event]));
    }

    fn sent(commands: &mut Receiver<Command>) -> Vec<Value> {
        std::iter::from_fn(|| commands.try_recv().ok())
            .filter_map(|command| match command {
                Command::Call("edit_message", params) => Some(params),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn unchanged_text_closes_and_a_remote_edit_needs_confirmation() {
        let (mut app, mut commands) = editing();
        save(&mut app);
        assert!(app.in_chat() && sent(&mut commands).is_empty());

        let _ = app.update(Action::Chat(ChatAction::Edit(EditAction::Last)));
        append(&mut app, "改过");
        let _ = app.update(Action::Focus(false));
        let remote = json!({"conversation":9,"id":1,"from":2,"content":"message","edited_at":2,"text":"其他设备"});
        notify(&mut app, "message_updated", remote);
        save(&mut app);
        assert!(matches!(app.dialog(), Some(Dialog::Confirm(_))));
        assert!(sent(&mut commands).is_empty());
        let _ = app.update(Action::Close);
        assert_eq!(app.dialog(), Some(&Dialog::EditMessage(1)));
        save(&mut app);
        let _ = app.update(Action::Accept);
        assert!(app.in_chat());
        assert_eq!(
            sent(&mut commands),
            [json!({"conversation":9,"message":1,"text":"改过原文"})]
        );
        assert_eq!(app.drafts[&9].text, "新消息草稿");
    }

    #[test]
    fn a_lost_message_keeps_the_text_but_cannot_be_saved() {
        let (mut app, mut commands) = editing();
        append(&mut app, "改过");
        app.connected = false;
        save(&mut app);
        assert_eq!(app.editing.notice, "连接已断开，恢复后可重新保存。");
        app.connected = true;
        notify(
            &mut app,
            "message_updated",
            json!({"id":1,"conversation":9,"deleted":true}),
        );
        assert_eq!(app.editing.notice, RETRACTED);
        save(&mut app);
        assert_eq!(app.dialog(), Some(&Dialog::EditMessage(1)));
        assert_eq!(app.editing.text.text(), "改过原文");
        assert!(sent(&mut commands).is_empty());
        app.close_timeline();
        assert_eq!(app.dialog(), Some(&Dialog::EditMessage(1)));
        assert_eq!(app.editing.notice, REMOVED);
        let _ = app.update(Action::Close);
        assert!(app.editing.text.text().is_empty());
    }

    #[test]
    fn the_latest_message_is_edited_without_loading_the_rest_of_the_history() {
        let (mut app, mut commands) = editing();
        app.pop_dialog();
        app.drafts.clear();
        app.timeline.has_newer = true;
        let edit = |app: &mut App, action| {
            let _ = app.update(Action::Chat(ChatAction::Edit(action)));
        };
        let _ = sent(&mut commands);
        edit(&mut app, EditAction::Last);
        let asked = commands.try_recv();
        assert!(
            matches!(asked, Ok(Command::Request("get_messages", params, _)) if params == json!({"conversation":9}))
        );
        let others = json!({"messages":[{"id":30,"from":3}],"has_more":true});
        edit(&mut app, EditAction::Found(9, Ok(others)));
        let asked = commands.try_recv();
        assert!(matches!(asked, Ok(Command::Request(_, params, _)) if params["before"] == 30));
        let own = json!({"id":20,"conversation":9,"from":2,"content":"message","edited_at":1,"text":"最新"});
        let page = json!({"messages":[own],"has_more":true});
        edit(&mut app, EditAction::Found(9, Ok(page)));
        assert_eq!(app.dialog(), Some(&Dialog::EditMessage(20)));
        assert_eq!(app.editing.text.text(), "最新");
        assert_eq!(app.timeline.messages.len(), 1);

        let remote = json!({"id":20,"conversation":9,"from":2,"content":"message","edited_at":2,"text":"其他设备"});
        notify(&mut app, "message_updated", remote);
        append(&mut app, "改过");
        save(&mut app);
        assert!(matches!(app.dialog(), Some(Dialog::Confirm(_))));
        let _ = app.update(Action::Close);
        let gone = json!({"id":20,"conversation":9,"deleted":true});
        notify(&mut app, "message_updated", gone);
        assert_eq!(app.editing.notice, RETRACTED);
    }
}
