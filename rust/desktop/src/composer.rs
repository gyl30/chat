use super::*;
use crate::view::{Ui, clip, link, rgb, secondary, skin, surface};
use iced::widget::{
    row,
    text_editor::{self, Binding, Content, Edit},
};
use std::sync::Arc;

fn mention_prefix(line: &str, column: usize) -> Option<&str> {
    let left = line.get(..column)?;
    let (before, query) = left.rsplit_once('@')?;
    if before.ends_with(chat_protocol::mention_word) || query.contains(['@', ' ', '\t', '\n']) {
        return None;
    }
    Some(query)
}

impl App {
    pub(super) fn can_type(&self) -> bool {
        self.can_post_to(self.timeline.id)
    }

    pub(super) fn posting(&self, room: &Value) -> chat_client::Posting {
        if Access::of(room) == Access::Direct
            && !find(&self.data.blocks, number(&room["user"])).is_null()
        {
            return chat_client::Posting::Blocked;
        }
        chat_client::Posting::for_room(
            room,
            self.data.conversations_at.unwrap_or_else(Instant::now),
        )
    }

    pub(super) fn may_send(&self, id: i64) -> bool {
        self.posting(find(&self.data.conversations, id)).writable()
    }

    pub(super) fn can_post_to(&self, id: i64) -> bool {
        self.connected && self.may_send(id)
    }

    pub(super) fn try_send_typing(&self, command: Option<Command>) {
        if let (Some(client), Some(command)) = (&self.client, command) {
            let _ = client.submit(command);
        }
    }

    pub(super) fn stop_typing(&mut self) {
        let command = self.timeline.typing.stop();
        self.try_send_typing(command);
    }

    pub(super) fn send_draft(&mut self, draft: Draft) {
        if !draft.text.trim().is_empty()
            && self.submit(Command::Send(draft.message(), Some(draft.clone())))
        {
            self.unsaved.remove(&draft.conversation);
            self.clear_sent_draft(&draft);
            self.info.clear();
        }
    }

    pub(super) fn finish_picture_draft(&mut self, draft: Draft) {
        let id = draft.conversation;
        if self.drafts.get(&id) != Some(&draft) {
            return;
        }
        if draft.picture_caption().is_none() {
            if self.can_post_to(id) {
                self.send_draft(draft);
            }
        } else {
            self.clear_sent_draft(&draft);
            self.unsaved.insert(id);
        }
    }

    fn clear_sent_draft(&mut self, draft: &Draft) {
        let id = draft.conversation;
        self.drafts.insert(
            id,
            Draft {
                conversation: id,
                edited: draft.edited.saturating_add(1),
                ..Draft::default()
            },
        );
        if self.timeline.id == id {
            self.stop_typing();
            self.load_editor("");
        }
    }

    pub fn load_editor(&mut self, text: &str) {
        if self.editor.text() != text {
            self.editor = Content::with_text(text);
            self.editor
                .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        }
    }

    pub fn edit(&mut self, change: text_editor::Action) {
        let edited = change.is_edit();
        let pasted =
            matches!(&change, text_editor::Action::Edit(Edit::Paste(text)) if !text.is_empty());
        self.editor.perform(change);
        if edited {
            self.change_draft(Action::Compose(self.editor.text()));
            if pasted && let Some(draft) = self.drafts.get(&self.timeline.id) {
                self.files.pasted_text(draft);
            }
        }
    }

    fn mention_query(&self) -> Option<String> {
        let cursor = self.editor.cursor().position;
        let line = self.editor.line(cursor.line)?;
        mention_prefix(&line.text, cursor.column).map(str::to_owned)
    }

    pub fn start_mention(&mut self) -> Task<Action> {
        if self.mention_query().is_none() {
            let cursor = self.editor.cursor().position;
            let add_space = self.editor.line(cursor.line).is_some_and(|line| {
                line.text
                    .get(..cursor.column)
                    .is_some_and(|left| left.ends_with(chat_protocol::mention_word))
            });
            let prefix = if add_space { " @" } else { "@" };
            self.edit(text_editor::Action::Edit(Edit::Paste(Arc::new(
                prefix.into(),
            ))));
        }
        operation::focus("compose")
    }

    pub fn insert_mention(&mut self, name: String) -> Task<Action> {
        if let Some(query) = self.mention_query() {
            let mut cursor = self.editor.cursor();
            let mut start = cursor.position;
            start.column -= query.len();
            cursor.selection = Some(start);
            self.editor.move_to(cursor);
            self.edit(text_editor::Action::Edit(Edit::Paste(Arc::new(format!(
                "{name} "
            )))));
        }
        operation::focus("compose")
    }

    pub fn can_mention_all(&self) -> bool {
        self.access(self.timeline.id) == Access::Group
            && number(&self.conversation()["speech_role"]) > 0
    }

    pub fn mention_everyone(&mut self) -> Task<Action> {
        if let Some(query) = self.mention_query() {
            let mut cursor = self.editor.cursor();
            let mut start = cursor.position;
            start.column -= query.len() + 1;
            cursor.selection = Some(start);
            self.editor.move_to(cursor);
            self.edit(text_editor::Action::Edit(Edit::Backspace));
            if !self
                .drafts
                .get(&self.timeline.id)
                .is_some_and(|draft| draft.mention_all)
            {
                self.change_draft(Action::MentionAll);
            }
        }
        operation::focus("compose")
    }

    pub fn mentions(&self) -> Option<Ui<'_>> {
        let query = self.mention_query()?.to_lowercase();
        let mut options = row![].spacing(6);
        let mut any = self.can_mention_all() && "全员".starts_with(&query);
        if any {
            options = options.push(link("@全员", Action::MentionEveryone));
        }
        for m in self
            .data
            .members
            .iter()
            .filter(|m| {
                m["id"] != self.user
                    && (name(m).to_lowercase().contains(&query)
                        || string(&m["username"]).to_lowercase().contains(&query))
            })
            .take(4)
        {
            let username = string(&m["username"]);
            options = options.push(link(
                format!("@{}", clip(username, 10)),
                Action::Mention(username.to_owned()),
            ));
            any = true;
        }
        any.then(|| options.wrap().into())
    }

    pub fn editor(&self) -> Ui<'_> {
        use appearance::Preference::*;
        let mode = self.mode();
        let metrics = &self.skin().metrics;
        let height = f32::from(metrics.compose.field_min_height);
        let font = f32::from(metrics.font.body);
        let vertical = ((height - font * 1.3) / 2.).max(2.);
        iced::widget::text_editor(&self.editor)
            .id("compose")
            .size(font)
            .style(move |theme, status| {
                let colors = &skin(theme).colors;
                let mut border = match mode {
                    Xp => iced::border::color(rgb(colors.input_border)).width(1),
                    Platinum => iced::border::color(iced::color!(0x888888)).width(1),
                    Aqua => iced::border::rounded(11)
                        .width(1)
                        .color(iced::color!(0xa6a6a6)),
                    _ => iced::Border::default(),
                };
                if matches!(status, text_editor::Status::Focused { .. }) {
                    border.color = rgb(colors.focus);
                }
                text_editor::Style {
                    placeholder: secondary(theme),
                    background: if mode == Dark {
                        rgb(colors.panel)
                    } else {
                        surface(theme)
                    }
                    .into(),
                    border,
                    ..text_editor::default(theme, status)
                }
            })
            .on_action(Action::Edit)
            .placeholder("输入消息…")
            .height(iced::Shrink)
            .min_height(height - 2. * vertical)
            .max_height(140.)
            .padding([vertical, 11.])
            .key_binding(|key| {
                if matches!(key.status, text_editor::Status::Focused { .. }) {
                    if sidebar::shortcut(&key.key, key.modifiers).is_some() {
                        return None;
                    }
                    match key.key.as_ref() {
                        keyboard::Key::Character("v")
                            if key.modifiers.command() && key.modifiers.shift() =>
                        {
                            return Some(Binding::Custom(Action::Files(files::FileAction::Paste(
                                false,
                            ))));
                        }
                        keyboard::Key::Named(keyboard::key::Named::ArrowUp)
                            if key.modifiers.is_empty()
                                && self
                                    .drafts
                                    .get(&self.timeline.id)
                                    .is_none_or(|d| d.text.is_empty() && d.reply_to == 0) =>
                        {
                            return Some(Binding::Custom(Action::EditLast));
                        }
                        keyboard::Key::Named(keyboard::key::Named::Enter)
                            if key.modifiers == keyboard::Modifiers::CTRL
                                || (!self.control_enter && key.modifiers.is_empty()) =>
                        {
                            return Some(Binding::Custom(Action::Send));
                        }
                        keyboard::Key::Named(
                            keyboard::key::Named::PageUp | keyboard::key::Named::PageDown,
                        ) => return None,
                        _ => {}
                    }
                }
                match Binding::from_key_press(key) {
                    Some(Binding::Paste) => Some(Binding::Sequence(vec![
                        Binding::Custom(Action::Files(files::FileAction::Paste(true))),
                        Binding::Paste,
                    ])),
                    other => other,
                }
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mention_all_replaces_the_query_and_requires_a_manager() {
        let mut app = App::default();
        app.timeline.id = 9;
        app.data.conversations = vec![json!({"id":9,"kind":"group","speech_role":0})];
        assert!(!app.permits(&Action::MentionEveryone));
        assert!(!app.permits(&Action::MentionAll));
        app.data.conversations[0]["speech_role"] = 1.into();
        app.load_editor("开会了 @全");
        let _ = app.update(Action::MentionEveryone);
        let draft = &app.drafts[&9];
        assert!(draft.mention_all);
        assert_eq!(draft.text, "开会了 ");
        assert_eq!(app.editor.text(), draft.text);
        let _ = app.update(Action::MentionAll);
        assert!(!app.drafts[&9].mention_all);
    }

    #[test]
    fn mention_respects_utf8_cursor_and_word_boundaries() {
        assert_eq!(
            mention_prefix("你好 @冰 你好", "你好 @冰".len()),
            Some("冰")
        );
        assert_eq!(mention_prefix("a@b", 3), None);
        assert_eq!(mention_prefix("का@b", "का@b".len()), Some("b"));
        assert_eq!(mention_prefix("Ⅳ@b", "Ⅳ@b".len()), None);
        assert_eq!(mention_prefix("@冰", 2), None);
        assert_eq!(mention_prefix("你好 @", "你好 @".len()), Some(""));
    }
}
