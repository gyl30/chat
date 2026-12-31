mod bubble;
mod edit;
mod menu;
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

    fn pinned_bar(&self, pin: &Value, message: i64) -> Ui<'static> {
        let room = self.timeline.id;
        let contact = find(items(&self.data.contacts["users"]), number(&pin["from"]));
        let remark = string(&contact["remark"]);
        let author = if remark.is_empty() { name(pin) } else { remark };
        let label = chat_client::pinned_summary(author, string(&pin["text"]));
        let jump = button(text(label).size(14).wrapping(text::Wrapping::None))
            .width(Fill)
            .clip(true)
            .style(button::text)
            .on_press_maybe(self.connected.then_some(Action::Open(room, Some(message))));
        let mut bar = row![jump].align_y(Center).spacing(6);
        if self.can_manage_group() {
            bar = bar.push(link("取消置顶消息", Action::Unpin { room, message }));
        }
        bar.into()
    }

    pub fn chat(&self) -> Ui<'_> {
        let c = self.conversation();
        let id = self.timeline.id;
        if id == 0 {
            return container(
                column![
                    text("Chat").size(36).font(BOLD).style(accent),
                    hint("选择左侧会话，或开始新的聊天"),
                    row![
                        btn("添加好友", Action::Show(Dialog::Friends)),
                        link("创建或加入群聊", Action::Show(Dialog::CreateGroup))
                    ]
                    .spacing(6)
                ]
                .spacing(16)
                .align_x(Center),
            )
            .center(Fill)
            .into();
        }
        let access = Access::of(c);
        let group = access == Access::Group;
        let status = if let Some(typing) = self.timeline.typing.status(group) {
            typing
        } else if access.channel() {
            let subscribers = number(&c["member_count"]).saturating_sub(1).max(0);
            if access == Access::ChannelOwner {
                format!("我的频道 #{id} · {subscribers} 位订阅者")
            } else {
                format!("频道 #{id} · {subscribers} 位订阅者")
            }
        } else if group {
            format!("{} 位成员", number(&c["member_count"]))
        } else if self.data.presence.is_online(number(&c["user"])) {
            "在线".into()
        } else {
            String::new()
        };
        let title = if c.is_null() { "聊天记录" } else { name(c) };
        let metrics = &self.skin().metrics;
        let mut titles = column![
            text(clip(title, 20))
                .font(appearance::semibold(&metrics.font))
                .size(f32::from(metrics.font.large))
        ];
        if !status.is_empty() {
            titles = titles.push(
                text(status)
                    .font(appearance::text_font(&metrics.font))
                    .size(f32::from(metrics.font.meta))
                    .color(rgb(self.skin().colors.text_secondary)),
            );
        }
        let details = button(
            row![
                container(self.room_avatar(c, metrics.chat.title_icon))
                    .center(f32::from(metrics.chat.title_button)),
                titles
            ]
            .spacing(f32::from(metrics.chat.header_spacing))
            .align_y(Center),
        )
        .padding(0)
        .style(button::text)
        .on_press(Action::Show(Dialog::Room(self.timeline.id)));
        let header = row![
            details,
            space::horizontal(),
            Icon::Search.button("搜索聊天记录", Action::Search(true), metrics)
        ]
        .align_y(Center);
        let mut top = column![
            self.header(
                container(header).padding(
                    iced::Padding::ZERO
                        .left(f32::from(metrics.message.side_margin))
                        .right(16)
                )
            )
        ]
        .spacing(6);
        if !string(&c["announcement"]).is_empty() {
            top = top.push(hint(format!(
                "公告　{}",
                clip(string(&c["announcement"]), 50)
            )))
        }
        if group && let Some(mid) = c["pinned_message"]["id"].as_i64() {
            top = top.push(self.pinned_bar(&c["pinned_message"], mid));
        }
        let mut history = column![]
            .width(Fill)
            .padding([0, metrics.message.side_margin]);
        if self.timeline.has_more
            && let Some(first) = self.timeline.messages.first()
        {
            let params = json!({"conversation":id,"before":first["id"]});
            history =
                history.push(container(rpc("查看更早消息", "get_messages", params)).center_x(Fill))
        }
        history = self.history(history, group);
        if self.timeline.has_newer
            && let Some(last) = self.timeline.messages.last()
        {
            let params = json!({"conversation":id,"after":last["id"]});
            history =
                history.push(container(rpc("查看后续消息", "get_messages", params)).center_x(Fill))
        }
        for pending in self
            .pending
            .iter()
            .filter(|p| p.params["conversation"] == id)
        {
            history = history.push(self.pending_bubble(pending));
        }
        if let Some(tasks) = self.file_tasks(Some(id)) {
            history = history.push(tasks)
        }
        let messages = self
            .kit()
            .scroll(history)
            .overlay()
            .id("messages")
            .width(Fill)
            .height(Fill)
            .on_scroll(|_| Action::Scrolled);
        let feed: Ui<'_> = match self.wallpaper.pattern(
            self.background,
            self.skin(),
            iced::widget::image::Handle::from_rgba,
        ) {
            Some(pattern) => iced::widget::stack![
                iced::widget::canvas(wallpaper::Backdrop(pattern))
                    .width(Fill)
                    .height(Fill),
                messages
            ]
            .into(),
            None => messages.into(),
        };
        let mut body = column![top, feed];
        if self.timeline.anchor.is_some()
            || self.timeline.has_newer
            || self.timeline.scrolled_up
            || !self.timeline.back.is_empty()
        {
            let label = if !self.timeline.back.is_empty() {
                "返回先前位置".to_owned()
            } else if number(&c["unread"]) > 0 {
                format!("返回最新消息 · {} 条未读", number(&c["unread"]))
            } else {
                "返回最新消息".into()
            };
            body = body.push(container(link(label, Action::JumpBack)).center_x(Fill))
        }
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
            self.compose(group)
        } else {
            self.read_only()
        }))
        .width(Fill)
        .height(Fill)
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
