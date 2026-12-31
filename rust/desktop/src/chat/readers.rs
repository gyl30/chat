//! 已读成员弹窗。
use super::*;
use crate::kit::Person;
use iced::widget::column;

const HEIGHT: f32 = 360.;
const ROW: u16 = 62;
const AVATAR: u16 = 48;

impl App {
    pub(crate) fn can_show_readers(&self, message: &Value) -> bool {
        self.access(self.timeline.id) == Access::Group
            && self.data.members_room == self.timeline.id
            && !self.data.members.is_empty()
            && message["from"] == self.user
            && message["deleted"] != true
    }

    pub(crate) fn readers_dialog(&self, message: i64) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().dialog;
        let padding = f32::from(sizes.padding);
        let width = f32::from(sizes.medium_width);
        let read = |member: &&Value| {
            let id = number(&member["id"]);
            self.timeline.receipts.member_read(id, message)
        };
        let rows = self.data.members.iter().filter(read).map(|member| {
            let id = number(&member["id"]);
            kit.person(Person {
                avatar: self.avatar_sized(string(&member["username"]), id, false, AVATAR),
                avatar_size: AVATAR,
                on_avatar: None,
                name: name(member).into(),
                about: "已读".into(),
                about_color: kit.colors().text_secondary,
                online: false,
                trailing: None,
                height: ROW,
                width: width - 2. * padding,
            })
            .into()
        });
        let list = kit
            .scroll(iced::widget::Column::with_children(rows))
            .id("readers")
            .width(Fill)
            .height(Fill);
        let content = column![
            kit.dialog_title("已读成员", None),
            container(list)
                .padding(iced::Padding::from([0., padding]).bottom(padding))
                .height(Fill)
        ];
        kit.dialog_box(content, width, HEIGHT)
    }
}
