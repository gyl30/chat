//! 消息列表右下角的按钮：返回上次阅读位置、前往未读消息或最新消息。
use super::*;
use crate::kit::{Look, Size, Status};
use crate::reading::Aim;

impl Timeline {
    fn next_unread(&self, user: i64) -> Option<i64> {
        self.messages
            .iter()
            .find(|m| {
                number(&m["id"]) > self.last_read && m["from"] != user && m["deleted"] != true
            })
            .map(|m| number(&m["id"]))
    }

    /// 已加载的内容是否接着已读位置，否则第一条未读消息不在其中。
    fn follows_read(&self) -> bool {
        !self.has_more
            || self
                .messages
                .first()
                .is_some_and(|m| number(&m["id"]) <= self.last_read)
    }
}

impl App {
    pub(crate) fn navigate(&mut self) -> Task<Action> {
        let id = self.timeline.id;
        if let Some(pos) = self.timeline.back.pop() {
            if find(&self.timeline.messages, pos.id).is_null() {
                self.timeline.restore = Some(pos);
                self.call("get_messages", json!({"conversation":id,"around":pos.id}));
                return Task::none();
            }
            return self.timeline.measure(Some(Aim::At(pos)), false);
        }
        if number(&self.conversation()["unread"]) > 0 {
            match self.timeline.next_unread(self.user) {
                Some(next) if self.timeline.follows_read() => {
                    return self.timeline.measure(Some(Aim::Next(next)), false);
                }
                None if !self.timeline.has_newer => {}
                _ => {
                    self.call(
                        "get_messages",
                        json!({"conversation":id,"capture_unread":true}),
                    );
                    return Task::none();
                }
            }
        }
        self.show_latest()
    }

    pub(super) fn navigator(&self) -> Option<Ui<'_>> {
        let timeline = &self.timeline;
        let returning = !timeline.back.is_empty();
        let unread = number(&self.conversation()["unread"]);
        let near = if unread > 0 {
            0.5
        } else {
            timeline.height / 2.
        };
        if timeline.messages.is_empty()
            || !(returning || timeline.has_newer || timeline.below > near)
        {
            return None;
        }
        let kit = self.kit();
        let enabled = self.connected && !timeline.loading;
        let ink = if enabled {
            kit.colors().text
        } else {
            kit.colors().text_muted
        };
        let count =
            (unread > 0 && !returning).then(|| kit.tinted(unread.to_string(), Size::Body, ink));
        let content = row![kit.glyph(kit::icon!("chevron-down"), 20, rgb(ink))]
            .push(count)
            .spacing(4)
            .align_y(Center);
        let modern = matches!(
            self.mode(),
            appearance::Preference::Light | appearance::Preference::Dark
        );
        let button = kit::press(container(content).center_y(36))
            .padding([0, 9])
            .on_press_maybe(enabled.then_some(Action::JumpBack))
            .paint(move |status, focused| {
                let status = match status {
                    Status::Pressed if modern => Status::Hovered,
                    status => status,
                };
                let mut face = kit.face(Look::Plain, status, focused);
                if modern {
                    face.border = face.border.rounded(kit.metrics().radius.pill);
                }
                face
            });
        let hint = if returning {
            "返回上次阅读位置"
        } else if unread > 0 {
            "前往未读消息"
        } else {
            "返回最新消息"
        };
        Some(
            container(kit.tooltip(button, hint))
                .align_right(Fill)
                .align_bottom(Fill)
                .padding(f32::from(kit.metrics().chat.navigator_inset))
                .into(),
        )
    }
}
