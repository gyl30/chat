use super::*;
use crate::appearance::rgb;
use crate::kit::{Entry, Face, Popup, Spot, Ui};
use chat_client::Posting;
use iced::{
    Padding, border,
    keyboard::{Modifiers, key::Named},
    widget::text_editor::{self, Binding, Content, Edit},
};
use std::sync::Arc;

/// 输入框最多显示的行数，超过后滚动。
const LINES: f32 = 6.;

/// 回车是否发送，否则换行。
fn sends(control_enter: bool, modifiers: Modifiers) -> bool {
    if modifiers.shift() || modifiers.alt() || modifiers.logo() {
        return false;
    }
    !control_enter || modifiers.control()
}

impl App {
    pub(super) fn can_type(&self) -> bool {
        self.can_post_to(self.timeline.id)
    }

    pub(super) fn posting(&self, room: &Value) -> Posting {
        if Access::of(room) == Access::Direct
            && !find(&self.data.blocks, number(&room["user"])).is_null()
        {
            return Posting::Blocked;
        }
        Posting::for_room(room)
    }

    /// 不能发言的原因；会话不存在或可以发言时为空。
    pub(super) fn posting_reason(&self, id: i64) -> Option<String> {
        let posting = self.posting(find(&self.data.conversations, id));
        Some(match posting {
            Posting::Subscriber => "仅频道所有者可发布消息".into(),
            Posting::Blocked => "已拉黑对方".into(),
            Posting::GroupMuted => "群聊已开启全员禁言".into(),
            Posting::Banned => "你已被永久禁言".into(),
            Posting::MutedUntil(_, until) if !posting.writable() => {
                let end = chrono::DateTime::from_timestamp_millis(until)?;
                let end = end.with_timezone(&chrono::Local);
                format!("你已被禁言至 {}", end.format("%m-%d %H:%M:%S"))
            }
            _ => return None,
        })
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
        if !draft.text.is_empty()
            && self.submit(Command::Send(draft.message(), Some(draft.clone())))
        {
            self.unsaved.remove(&draft.conversation);
            self.clear_sent_draft(&draft);
        }
    }

    pub(super) fn clear_sent_draft(&mut self, draft: &Draft) {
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
        self.editor.perform(change);
        if edited {
            self.change_draft(Action::Compose(self.editor.text()));
        }
    }

    pub fn can_mention_all(&self) -> bool {
        self.access(self.timeline.id) == Access::Group
            && number(&self.conversation()["speech_role"]) > 0
    }

    pub fn mention_menu(&self, spot: Spot) -> Action {
        let mut entries = Vec::new();
        if self.can_mention_all() {
            entries.push(Entry::plain("@所有人", Action::MentionEveryone));
        }
        let mut members: Vec<_> = self
            .data
            .members
            .iter()
            .filter(|member| member["id"] != self.user)
            .collect();
        members.sort_by(|a, b| chat_client::natural_compare(name(a), name(b)));
        entries.extend(members.into_iter().map(|member| {
            let username = string(&member["username"]);
            let mention = username.strip_prefix("bot@").unwrap_or(username);
            let label = match name(member) {
                shown if shown == mention => shown.to_owned(),
                shown => format!("{shown} (@{mention})"),
            };
            Entry::plain(label, Action::Mention(username.to_owned()))
        }));
        Popup::below(spot, entries)
    }

    pub fn insert_mention(&mut self, username: &str) -> Task<Action> {
        if let Some(alias) = username.strip_prefix("bot@") {
            // 只有消息开头的别名才会投递给机器人，保留已经输入的正文。
            self.editor.perform(text_editor::Action::Move(
                text_editor::Motion::DocumentStart,
            ));
            self.edit(text_editor::Action::Edit(Edit::Paste(Arc::new(format!(
                "@{alias} "
            )))));
            self.editor
                .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
            return operation::focus("compose");
        }
        let cursor = self.editor.cursor();
        let start = cursor
            .selection
            .filter(|end| (end.line, end.column) < (cursor.position.line, cursor.position.column))
            .unwrap_or(cursor.position);
        let glued = self.editor.line(start.line).is_some_and(|line| {
            line.text
                .get(..start.column)
                .and_then(|left| left.chars().next_back())
                .is_some_and(|before| !before.is_whitespace())
        });
        let gap = if glued { " " } else { "" };
        self.edit(text_editor::Action::Edit(Edit::Paste(Arc::new(format!(
            "{gap}@{username} "
        )))));
        operation::focus("compose")
    }

    pub fn mention_everyone(&mut self) {
        if !self
            .drafts
            .get(&self.timeline.id)
            .is_some_and(|draft| draft.mention_all)
        {
            self.change_draft(Action::MentionAll);
        }
    }

    /// 输入框为空，也没有回复。
    pub(super) fn idle_draft(&self) -> bool {
        self.drafts
            .get(&self.timeline.id)
            .is_none_or(|draft| draft.text.is_empty() && draft.reply_to == 0)
    }

    pub fn editor(&self) -> Ui<'_> {
        use appearance::Preference::*;
        let kit = self.kit();
        let colors = kit.colors();
        let line = kit::Kit::wrapped_line(kit.px(kit::Size::Body));
        let height = f32::from(kit.metrics().compose.field_min_height);
        let vertical = (height - line) / 2.;
        let inset = (vertical - 0.5).floor().max(0.);
        let padding = Padding::new(inset).top(vertical - 1.).bottom(vertical + 1.);
        let blocked = self.posting(self.conversation()) == Posting::Blocked;
        let placeholder = if blocked {
            "已拉黑对方"
        } else if self.bot_chat() {
            "输入消息，或按 / 查看指令"
        } else {
            "输入消息…"
        };
        let plain = self.idle_draft();
        let control_enter = self.control_enter;
        let single = match self.bot_commands().as_slice() {
            [only] => Some(only.text.clone()),
            _ => None,
        };
        kit.area_frame(
            placeholder,
            &self.editor,
            [height, LINES * line + 2. * vertical],
            padding,
            move |editor| {
                let editor = editor.id("compose").key_binding(move |key| {
                    if !matches!(key.status, text_editor::Status::Focused { .. }) {
                        return None;
                    }
                    if sidebar::shortcut(&key.key, key.modifiers).is_some() {
                        return None;
                    }
                    if let keyboard::Key::Named(named) = key.key {
                        match named {
                            Named::Tab
                                if key.modifiers.is_empty()
                                    && let Some(text) = &single =>
                            {
                                return Some(Binding::Custom(Action::CompleteCommand(
                                    text.clone(),
                                )));
                            }
                            Named::ArrowUp if plain && key.modifiers.is_empty() => {
                                return Some(Binding::Custom(Action::Chat(
                                    chat::ChatAction::Edit(chat::EditAction::Last),
                                )));
                            }
                            Named::Enter if sends(control_enter, key.modifiers) => {
                                return Some(Binding::Custom(Action::Send));
                            }
                            Named::Enter => return Some(Binding::Enter),
                            Named::PageUp | Named::PageDown => return None,
                            _ => {}
                        }
                    }
                    match Binding::from_key_press(key) {
                        Some(Binding::Paste) => {
                            Some(Binding::Custom(Action::Files(files::FileAction::Paste)))
                        }
                        other => other,
                    }
                });
                if blocked {
                    editor
                } else {
                    editor.on_action(Action::Edit)
                }
            },
            move |_, focused| {
                let mut border = match kit.mode {
                    Xp => border::color(rgb(colors.input_border)).width(1),
                    Platinum => border::color(iced::color!(0x888888)).width(1),
                    Aqua => border::rounded(11).width(1).color(iced::color!(0xa6a6a6)),
                    _ => iced::Border::default(),
                };
                if focused {
                    border.color = rgb(colors.focus);
                }
                let background = if kit.mode == Dark {
                    colors.panel
                } else {
                    colors.surface
                };
                Face {
                    background: Some(rgb(background).into()),
                    border,
                    ..Face::default()
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_insert_a_username_and_everyone_requires_a_manager() {
        let mut app = App::default();
        app.timeline.id = 9;
        app.data.conversations = vec![json!({"id":9,"kind":"group","speech_role":0})];
        assert!(!app.permits(&Action::MentionEveryone));
        assert!(!app.permits(&Action::MentionAll));
        app.data.conversations[0]["speech_role"] = 1.into();
        app.load_editor("开会了");
        let _ = app.update(Action::Mention("bing".into()));
        assert_eq!(app.drafts[&9].text, "开会了 @bing ");
        let _ = app.update(Action::Mention("yu".into()));
        assert_eq!(app.drafts[&9].text, "开会了 @bing @yu ");
        let _ = app.update(Action::Mention("bot@Build_1".into()));
        assert_eq!(app.drafts[&9].text, "@Build_1 开会了 @bing @yu ");
        for _ in 0..2 {
            let _ = app.update(Action::MentionEveryone);
            assert!(app.drafts[&9].mention_all);
        }
        let _ = app.update(Action::MentionAll);
        assert!(!app.drafts[&9].mention_all);
    }

    #[test]
    fn enter_sends_or_breaks_the_line_like_the_other_client() {
        use Modifiers as M;
        for (modifiers, plain, control) in [
            (M::empty(), true, false),
            (M::CTRL, true, true),
            (M::SHIFT, false, false),
            (M::ALT, false, false),
            (M::LOGO, false, false),
            (M::CTRL | M::SHIFT, false, false),
        ] {
            assert_eq!(sends(false, modifiers), plain, "{modifiers:?}");
            assert_eq!(sends(true, modifiers), control, "{modifiers:?}");
        }
    }

    #[test]
    fn the_reason_for_being_silent_is_shown() {
        let mut app = App::default();
        app.data.blocks.push(json!({"id":7}));
        app.data.conversations = vec![
            json!({"id":1,"kind":"direct","user":7}),
            json!({"id":2,"kind":"group","group_muted":true}),
            json!({"id":3,"kind":"group","speech_until":-1}),
            json!({"id":4,"kind":"channel","speech_role":0}),
            json!({"id":5,"kind":"group","speech_until":now() - 5}),
            json!({"id":6,"kind":"group","speech_until":now() + 60_000}),
        ];
        let reason = |id| app.posting_reason(id);
        assert_eq!(reason(1).as_deref(), Some("已拉黑对方"));
        assert_eq!(reason(2).as_deref(), Some("群聊已开启全员禁言"));
        assert_eq!(reason(3).as_deref(), Some("你已被永久禁言"));
        assert_eq!(reason(4).as_deref(), Some("仅频道所有者可发布消息"));
        assert_eq!(reason(5), None);
        assert!(reason(6).unwrap().starts_with("你已被禁言至 "));
        assert_eq!(reason(99), None);
    }
}
