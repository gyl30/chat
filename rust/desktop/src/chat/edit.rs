use super::*;
use chat_client::MessageRevision;

#[derive(Default)]
pub(crate) struct EditDraft {
    pub text: String,
    original: String,
    revision: MessageRevision,
    pub confirm: Option<MessageRevision>,
}

impl EditDraft {
    pub(super) fn new(message: &Value) -> Self {
        let text = string(&message["text"]).to_owned();
        Self {
            original: text.clone(),
            text,
            revision: MessageRevision::of(message),
            confirm: None,
        }
    }

    pub(super) fn controls(&self, message: i64) -> Ui<'static> {
        let save = Action::SaveEdit(message, self.confirm);
        if self.confirm.is_some() {
            row![
                hint("此消息已在其他设备上修改。继续保存将覆盖最新内容。"),
                space::horizontal(),
                link("返回编辑", Action::ContinueEdit),
                btn("继续保存", save),
            ]
            .spacing(6)
            .align_y(Center)
            .into()
        } else {
            row![
                input("修改消息", &self.text, Field::Edit)
                    .id("edit-message")
                    .on_submit(save.clone()),
                btn("保存编辑", save),
                link("取消", Action::Menu(Menu::Closed)),
            ]
            .spacing(6)
            .align_y(Center)
            .into()
        }
    }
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

    pub(crate) fn edit_last_message(&mut self) -> Task<Action> {
        if self.timeline.menu != Menu::Closed || !self.timeline.selection.is_empty() {
            return Task::none();
        }
        let Some(latest) = self
            .timeline
            .messages
            .iter()
            .rev()
            .find(|m| m["from"] == self.user && m["deleted"] != true)
            .filter(|m| self.editable(m))
        else {
            return Task::none();
        };
        self.timeline.selected = number(&latest["id"]);
        self.toggle_menu(Menu::Edit)
    }

    pub(crate) fn save_edit(&mut self, id: i64, confirmation: Option<MessageRevision>) {
        if self.timeline.menu != Menu::Edit
            || self.timeline.selected != id
            || self.timeline.edit.confirm != confirmation
        {
            return;
        }
        let message = find(&self.timeline.messages, id);
        if !self.editable(message) {
            self.info = "当前无法修改这条消息".into();
            return;
        }
        let edit = &mut self.timeline.edit;
        let revision = MessageRevision::of(message);
        if edit.text == edit.original || edit.text == string(&message["text"]) {
            self.timeline.menu = Menu::Closed;
            self.timeline.selected = 0;
        } else if edit.text.is_empty() || edit.text.contains('\0') {
            self.info = "消息内容不能为空或包含空字符".into();
        } else if (edit.revision != revision || edit.original != string(&message["text"]))
            && edit.confirm != Some(revision)
        {
            if edit.confirm.replace(revision).is_some() {
                self.info = "消息再次更新，请重新确认".into();
            }
        } else {
            let params = json!({"conversation":self.timeline.id,"message":id,"text":edit.text});
            if self.submit(Command::Call("edit_message", params)) {
                self.timeline.menu = Menu::Closed;
                self.info.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_edits_require_confirmation_and_retraction_cancels_it() {
        let mut app = App {
            user: 2,
            connected: true,
            ..Default::default()
        };
        app.timeline.id = 9;
        app.data.conversations = vec![json!({"id":9,"kind":"group"})];
        let message = |t, body| json!({"conversation":9,"id":1,"from":2,"content":"message","edited_at":t,"text":body});
        app.timeline.messages = vec![message(1, "原文")];
        let _ = app.update(Action::EditLast);
        let _ = app.update(Action::Input(Field::Edit, "本机编辑".into()));
        for t in [2, 3] {
            let _ = app.update(Action::Events(vec![Event::Notification(
                "message_updated".into(),
                message(t, "其他设备修改"),
            )]));
            let _ = app.update(Action::SaveEdit(1, app.timeline.edit.confirm));
            assert_eq!(app.timeline.edit.confirm, Some(MessageRevision::Edited(t)));
            assert_eq!(app.timeline.edit.text, "本机编辑");
        }
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.menu, Menu::Edit);
        assert!(app.timeline.edit.confirm.is_none());
        let _ = app.update(Action::SaveEdit(1, app.timeline.edit.confirm));
        let _ = app.update(Action::Events(vec![Event::Notification(
            "message_updated".into(),
            json!({"id":1,"conversation":9,"deleted":true}),
        )]));
        assert_eq!(app.timeline.menu, Menu::Closed);
        assert!(app.timeline.edit.text.is_empty());
    }

    fn editing_with_a_draft() -> App {
        let mut app = App {
            user: 2,
            connected: true,
            focused: true,
            ..Default::default()
        };
        app.data.conversations = vec![
            json!({"id":9,"kind":"group"}),
            json!({"id":10,"kind":"group"}),
        ];
        app.timeline.id = 9;
        app.timeline.messages =
            vec![json!({"conversation":9,"id":1,"from":2,"content":"message","text":"原文"})];
        let _ = app.update(Action::Compose("新消息草稿".into()));
        let _ = app.update(Action::EditLast);
        let _ = app.update(Action::Input(Field::Edit, "改完了".into()));
        app
    }

    #[test]
    fn switching_windows_keeps_the_edit_apart_from_the_draft() {
        let mut app = editing_with_a_draft();
        let (client, mut commands) = tokio::sync::mpsc::channel(64);
        app.client = Some(Client::from_parts(client, "/dev/null".into()));
        let _ = app.update(Action::Focus(false));
        let _ = app.update(Action::FlushDraft);
        let _ = app.update(Action::Focus(true));
        assert_eq!(app.timeline.menu, Menu::Edit);
        assert_eq!(app.timeline.edit.text, "改完了");
        let _ = app.update(Action::SaveEdit(1, None));
        let (mut edits, mut drafts) = (Vec::new(), Vec::new());
        while let Ok(command) = commands.try_recv() {
            match command {
                Command::Call("edit_message", params) => edits.push(params),
                Command::Save(draft) => drafts.push((draft.conversation, draft.text)),
                _ => {}
            }
        }
        assert_eq!(
            edits,
            [json!({"conversation":9,"message":1,"text":"改完了"})]
        );
        assert_eq!(drafts, [(9, "新消息草稿".to_owned())]);
    }

    #[test]
    fn an_edit_kept_across_windows_does_not_follow_to_another_conversation() {
        let mut app = editing_with_a_draft();
        let _ = app.update(Action::Focus(false));
        let _ = app.update(Action::Open(10, None));
        let _ = app.update(Action::Focus(true));
        assert_eq!(app.timeline.menu, Menu::Closed);
        assert!(app.timeline.edit.text.is_empty());
        assert!(app.editor.text().trim().is_empty());
        assert!(!app.drafts.contains_key(&10));
        let _ = app.update(Action::Open(9, None));
        assert_eq!(app.editor.text().trim(), "新消息草稿");
    }

    #[test]
    fn switching_windows_still_closes_the_message_menu() {
        let mut app = editing_with_a_draft();
        let _ = app.update(Action::Context(1));
        let _ = app.update(Action::Focus(false));
        assert_eq!(app.timeline.menu, Menu::Closed);
    }
}
