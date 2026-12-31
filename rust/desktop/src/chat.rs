mod actions;
mod attach;
mod edit;
mod header;
mod menu;
mod navigator;
mod picker;
mod readers;
mod rows;
mod toolbar;
mod wallpaper;
pub(crate) use wallpaper::Backdrop;

use super::*;
use crate::view::*;
pub(super) use actions::{ChatAction, Pick};
pub(super) use attach::{AttachAction, AttachHover};
pub(super) use edit::{CLEARED, EditAction, EditDraft};
use iced::{
    Center, Fill,
    widget::{column, container, row, space},
};
pub(super) use menu::{Bookmark, Subject};
pub(super) use rows::{
    Event as RowEvent, SnapshotEvent, clock_label, file_row, snapshot, transfer_label,
};

/// 没有内容时留一个空位，使后面的控件保持自己的状态。
fn slot(part: Option<Ui<'_>>) -> Ui<'_> {
    part.unwrap_or_else(|| iced::widget::space().into())
}

impl App {
    pub(super) fn can_manage_group(&self) -> bool {
        self.connected
            && self.data.permissions_synced
            && self.access(self.timeline.id) == Access::Group
            && number(&self.conversation()["speech_role"]) > 0
    }

    pub fn chat(&self) -> Ui<'_> {
        let id = self.timeline.id;
        if id == 0 {
            return self.backdrop(self.list_hint("选择一个对话开始聊天"));
        }
        let c = self.conversation();
        let access = Access::of(c);
        let top = if self.timeline.choosing() {
            self.selection_bar()
        } else {
            self.chat_header()
        };
        // 没有内容的位置也留一项，提示条出现或消失时消息列表保持滚动位置。
        column![
            top,
            slot(self.connection_pill()),
            slot(self.pinned_bar(c)),
            slot(self.status_line()),
            iced::widget::stack![self.feed(access)].push(self.drop_hint()),
            self.compose()
        ]
        .width(Fill)
        .height(Fill)
        .into()
    }

    /// 消息列表，以及叠在上面的提示和返回按钮。
    fn feed(&self, access: Access) -> Ui<'_> {
        let id = self.timeline.id;
        let kit = self.kit();
        let history = self.history(access);
        let empty = self.timeline.messages.is_empty()
            && !self.pending.iter().any(|p| p.params["conversation"] == id)
            && self.outgoing(id).is_empty();
        let choosing = self.timeline.choosing();
        let rows = self.timeline.messages.iter().filter(|_| choosing);
        let picker = picker::Picker {
            content: history,
            rows: rows
                .map(|m| number(&m["id"]))
                .map(|id| (reading::bubble(id), id))
                .collect(),
            active: choosing,
        };
        let list = kit
            .scroll(picker)
            .overlay()
            .id("messages")
            .width(Fill)
            .height(Fill)
            .on_scroll(|_| Action::Scrolled);
        let mut layers = iced::widget::stack![list];
        if empty {
            layers = layers.push(if self.timeline.loading {
                container(kit.loading("正在加载消息…")).center(Fill).into()
            } else {
                self.list_hint(match access {
                    _ if access.channel() => "频道暂时没有发布内容",
                    Access::Group => "还没有消息，来说点什么吧",
                    _ => "还没有消息，打个招呼吧",
                })
            });
        }
        self.backdrop(layers.push(self.navigator()))
    }

    fn backdrop<'a>(&'a self, content: impl Into<Ui<'a>>) -> Ui<'a> {
        let pattern = self.wallpaper.pattern(
            self.background,
            self.skin(),
            iced::widget::image::Handle::from_rgba,
        );
        let content = content.into();
        match pattern {
            Some(pattern) => iced::widget::stack![
                iced::widget::canvas(Backdrop(pattern))
                    .width(Fill)
                    .height(Fill),
                content
            ]
            .into(),
            None => content,
        }
    }

    fn list_hint<'a>(&self, label: &'a str) -> Ui<'a> {
        let kit = self.kit();
        let c = kit.colors();
        let background = rgb(c.scrim).scale_alpha(0.68);
        let radius = f32::from(kit.metrics().radius.pill);
        let label = kit
            .semibold(label, kit::Size::Large)
            .color(rgb(c.badge_text));
        container(
            container(label)
                .padding([6, 14])
                .style(move |_| panel(background, radius)),
        )
        .center(Fill)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpin_needs_the_same_group_pin_and_current_manager_rights() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.data.permissions_synced = true;
        app.timeline.id = 8;
        app.data.conversations =
            vec![json!({"id":8,"kind":"group","speech_role":1,"pinned_message":{"id":42}})];
        let unpin = Action::Unpin {
            room: 8,
            message: 42,
        };
        assert!(app.permits(&unpin));
        app.data.conversations[0]["pinned_message"]["id"] = 44.into();
        assert!(!app.permits(&unpin));
        app.data.conversations[0]["pinned_message"]["id"] = 42.into();
        app.data.conversations[0]["speech_role"] = 0.into();
        assert!(!app.permits(&unpin));
        app.data.conversations[0]["speech_role"] = 2.into();
        assert!(app.permits(&unpin));
        app.data.conversations[0]["kind"] = "channel".into();
        assert!(!app.permits(&unpin));
        app.data.conversations[0]["kind"] = "group".into();
        let _ = app.event(Event::Offline);
        assert!(!app.permits(&unpin));
    }
}
