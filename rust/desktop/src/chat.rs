mod bubble;
mod edit;
mod header;
mod menu;
mod navigator;
mod toolbar;
mod wallpaper;

use super::*;
use crate::view::*;
pub(super) use edit::EditDraft;
use iced::{
    Center, Fill,
    widget::{button, column, container, row, space, text},
};
pub(super) use menu::{Bookmark, Menu};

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
        let body = column![self.chat_header()]
            .push(self.connection_pill())
            .push(self.pinned_bar(c))
            .push(self.status_line())
            .push(self.feed(access));
        let mut body = column![body];
        if !self.timeline.selection.is_empty() {
            let selected = &self.timeline.selection;
            let mut tools = row![
                hint(format!("已选 {} 条消息", selected.len())),
                space::horizontal(),
                link("复制", Action::CopySelection)
            ]
            .align_y(Center)
            .spacing(8);
            if selected.len() > 1 {
                tools = tools.push(link(
                    "合并转发",
                    Action::Show(Dialog::Forward(
                        self.timeline.selection.iter().copied().collect(),
                    )),
                ));
            }
            body = body.push(tools.push(link("取消", Action::ToggleSelection(0))));
        }
        let selected = if self.timeline.selected > 0 {
            find(&self.timeline.messages, self.timeline.selected)
        } else {
            &Value::Null
        };
        let mut body = column![self.with_menu(body.into(), selected, access)];
        if !selected.is_null() && selected["deleted"] != true {
            body = body.push(self.actions(selected, access));
        }
        container(body.push(if access.writable() {
            self.compose(access == Access::Group)
        } else {
            self.read_only()
        }))
        .width(Fill)
        .height(Fill)
        .into()
    }

    /// 消息列表，以及叠在上面的提示和返回按钮。
    fn feed(&self, access: Access) -> Ui<'_> {
        let id = self.timeline.id;
        let kit = self.kit();
        let mut history = column![]
            .width(Fill)
            .padding([0, kit.metrics().message.side_margin]);
        history = self.history(history, access == Access::Group);
        let mut empty = self.timeline.messages.is_empty();
        for pending in self
            .pending
            .iter()
            .filter(|p| p.params["conversation"] == id)
        {
            empty = false;
            history = history.push(self.pending_bubble(pending));
        }
        if let Some(tasks) = self.file_tasks(Some(id)) {
            history = history.push(tasks)
        }
        let list = kit
            .scroll(history)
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
                iced::widget::canvas(wallpaper::Backdrop(pattern))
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
