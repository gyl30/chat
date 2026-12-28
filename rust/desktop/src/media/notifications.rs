use super::*;
pub(super) use chat_ui_media::notifications::Notices;
use chat_ui_media::notifications::{Conversation, Preferences};
use iced::widget::checkbox;

impl App {
    pub(crate) fn window_action(&mut self) -> Task<Action> {
        use chat_ui_media::desktop::WindowAction;
        use iced::window;
        match self.desktop.poll(self.user != 0, &self.media.notices) {
            Some(WindowAction::Show(token)) => window::oldest().and_then(move |id| {
                window::set_mode(id, window::Mode::Windowed)
                    .chain(window::minimize(id, false))
                    .chain(window::gain_focus(id))
                    .chain(match token.clone() {
                        Some(token) => {
                            window::run(id, move |handle| token.activate(handle)).discard()
                        }
                        None => Task::none(),
                    })
            }),
            Some(WindowAction::Quit) => iced::exit(),
            None => Task::none(),
        }
    }

    pub(crate) fn notification_tools(&self) -> Ui<'_> {
        let Preferences { enabled, preview } = self.media.notices.preferences();
        let mut options = row![
            checkbox(enabled)
                .label("桌面通知")
                .on_toggle(|value| Action::Media(MediaAction::Notifications(value)))
        ]
        .spacing(20);
        if enabled {
            options = options.push(
                checkbox(preview)
                    .label("显示消息预览")
                    .on_toggle(|value| Action::Media(MediaAction::Preview(value))),
            );
        }
        if chat_ui_media::desktop::TRAY_SUPPORTED {
            options = options.push(
                checkbox(self.desktop.close_to_tray())
                    .label("关闭时收至托盘")
                    .on_toggle(|value| Action::Media(MediaAction::CloseToTray(value))),
            );
        }
        options.into()
    }

    pub(super) fn toggle_notice(&mut self, action: MediaAction) -> Task<Action> {
        let notices = &mut self.media.notices;
        let mut next = notices.preferences();
        match action {
            MediaAction::Notifications(value) => next.enabled = value,
            MediaAction::Preview(value) => next.preview = value,
            _ => return Task::none(),
        }
        if notices.set_preferences(next).is_err() {
            self.info = "无法保存通知设置，请检查配置目录权限".into();
        }
        Task::none()
    }

    pub(super) fn notices(&mut self, event: &Event) -> Task<Action> {
        let reading = self.can_read()
            && self.timeline.anchor.is_none()
            && !self.timeline.scrolled_up
            && !self.timeline.has_newer;
        let notices = &mut self.media.notices;
        notices.observe(event, self.user, None);
        if reading {
            notices.discard_through(self.timeline.id, i64::MAX);
        }
        let (rooms, complete) = match event {
            Event::Notification(kind, _) if kind == "message" => {
                (self.data.conversations.as_slice(), false)
            }
            Event::Reply {
                method: "get_conversations",
                result,
                ..
            } => (items(&result["conversations"]), !result["next"].is_object()),
            _ => return Task::none(),
        };
        notices.flush(
            |id| {
                let room = find(rooms, id);
                (!room.is_null()).then(|| Conversation::from(room))
            },
            complete,
        );
        Task::none()
    }
}
