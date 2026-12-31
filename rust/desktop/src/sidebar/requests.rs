//! 会话列表上方的好友申请和入群申请。
use super::*;
use iced::widget::column;

impl App {
    pub(super) fn request_rows(&self) -> Column<'_, Action> {
        let mut rows = column![];
        for request in items(&self.data.requests["incoming"]) {
            let user = &request["user"];
            let id = number(&user["id"]);
            let avatar = self.user_avatar(name(user), id, self.skin().metrics.conversation.avatar);
            rows = rows.push(self.notice_row(
                avatar,
                name(user),
                "好友申请".into(),
                None,
                Dialog::User(id),
            ));
        }
        let count: i64 = self
            .data
            .conversations
            .iter()
            .map(|room| number(&room["join_requests"]))
            .sum();
        if count > 0 {
            let kit = self.kit();
            let c = kit.colors();
            let radius = kit.metrics().radius.row_avatar;
            let icon = container(kit.glyph(icon!("groups"), 22, rgb(c.text_secondary)))
                .center(f32::from(kit.metrics().conversation.avatar))
                .style(move |_| {
                    container::background(rgb(c.subtle)).border(border::rounded(radius))
                });
            rows = rows.push(self.notice_row(
                icon.into(),
                "入群申请",
                chat_theme::conversation::unread_label(count, false),
                Some(format!("{count} 个申请待处理")),
                Dialog::JoinRequests,
            ));
        }
        rows
    }

    fn notice_row<'a>(
        &self,
        avatar: Ui<'a>,
        title: &str,
        tag: String,
        detail: Option<String>,
        dialog: Dialog,
    ) -> Ui<'a> {
        let kit = self.kit();
        let c = kit.colors();
        let bar = &kit.metrics().sidebar;
        let gap = f32::from(bar.request_spacing);
        let room = self.row_text_width() - gap - kit.width(&tag, Size::Small, kit.regular_font());
        let title = kit.elide(title, Size::Title, kit.semibold_font(), room);
        let top = row![
            kit.semibold(title, Size::Title)
                .color(rgb(c.text))
                .width(Fill),
            kit.tinted(tag, Size::Small, c.accent)
        ]
        .spacing(gap)
        .align_y(Center);
        let labels = column![top]
            .push(detail.map(|detail| kit.muted(detail, Size::Meta)))
            .spacing(f32::from(bar.request_column_spacing))
            .width(Fill);
        self.room_list_row(avatar, container(labels).center_y(Fill))
            .on_press(Action::Show(dialog))
            .look(kit, Look::Row)
            .into()
    }
}
