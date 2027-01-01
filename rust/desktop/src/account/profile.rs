//! 自己的资料页里与其他用户不同的部分。
use super::*;
use crate::media::MediaAction;
use iced::widget::column;

const UPDATING: &str = "正在更新头像…";

#[derive(Clone, Debug)]
pub enum Event {
    ChooseAvatar,
    RemoveAvatar,
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Profile(event).into()
    }
}

impl App {
    pub(super) fn own_update(&mut self, event: Event) -> Task<Action> {
        if !self.connected || self.updating_avatar() {
            return Task::none();
        }
        self.account.avatar_status = UPDATING.into();
        match event {
            Event::ChooseAvatar => self.handle(Action::Media(MediaAction::Choose(None))),
            Event::RemoveAvatar => {
                self.call("clear_avatar", json!({}));
                Task::none()
            }
        }
    }

    fn updating_avatar(&self) -> bool {
        self.account.avatar_status == UPDATING
    }

    /// 修改自己的头像已结束，失败时说明原因。
    pub(crate) fn avatar_updated(&mut self, error: String) {
        self.account.avatar_status = error;
    }

    /// 名称下面的「编辑资料」和「更换头像」。
    pub(crate) fn own_actions(&self, loaded: bool) -> Ui<'_> {
        let kit = self.kit();
        let edit = (loaded && self.connected).then_some(Action::Show(Dialog::EditProfile));
        let change =
            (self.connected && !self.updating_avatar()).then(|| Event::ChooseAvatar.into());
        row![
            kit.tile(icon!("settings"), "编辑资料", false, edit),
            kit.tile(icon!("image"), "更换头像", false, change),
        ]
        .spacing(f32::from(kit.metrics().profile.actions_spacing))
        .into()
    }

    /// 用户名和简介下面的内容。
    pub(crate) fn own_entries(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().profile;
        let remove = self.has_avatar(self.user, false).then(|| {
            kit.button("移除头像", Look::Plain)
                .width(Fill)
                .on_press_maybe(
                    (self.connected && !self.updating_avatar()).then(|| Event::RemoveAvatar.into()),
                )
        });
        let saved = kit
            .entry(Line {
                chevron: false,
                ..Line::new(
                    icon!("bookmark"),
                    "消息收藏",
                    self.connected.then_some(Action::Show(Dialog::Bookmarks)),
                )
            })
            .height(Kit::PROFILE_ENTRY_HEIGHT);
        let status = &self.account.avatar_status;
        let status = (!status.is_empty()).then(|| kit.text(status, Size::Body));
        let [left, _, right, bottom] = sizes.info_margins;
        column![]
            .push(remove)
            .push(status)
            .push(saved)
            .spacing(f32::from(sizes.info_spacing))
            .padding(margins([left, 0, right, bottom]))
            .into()
    }
}
