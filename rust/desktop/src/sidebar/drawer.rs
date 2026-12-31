//! 从左侧滑出的主菜单。
use super::*;
use crate::kit::{Effect, Face, Fade, Glyph, STANDARD, Status, animate, unfocus};
use iced::Background;
use iced::widget::column;

pub(crate) const DRAWER: &str = "drawer";

impl Sidebar {
    /// 打开会话后，列表的当前行回到这个会话。
    pub(crate) fn follow_open_room(&mut self) {
        self.current = None;
        self.outlined = false;
    }

    pub(crate) fn drawer_open(&self) -> bool {
        self.drawer.is_open()
    }
}

impl App {
    pub(crate) fn open_drawer(&mut self, open: bool) -> Task<Action> {
        self.sidebar.drawer.go(open, self.motion(STANDARD));
        if open { unfocus() } else { Task::none() }
    }

    pub(crate) fn with_drawer<'a>(&'a self, workspace: Ui<'a>) -> Ui<'a> {
        let fade: Fade = self.sidebar.drawer;
        if !fade.visible() {
            return workspace;
        }
        let kit = self.kit();
        let (color, alpha) = (rgb(kit.colors().scrim), kit.skin.opacity.scrim);
        let shade = container(space::horizontal())
            .width(Fill)
            .height(Fill)
            .style(move |_| container::background(color.scale_alpha(alpha * fade.value())));
        let shade = mouse_area(shade).on_press(Action::Sidebar(SidebarAction::Drawer(false)));
        let sheet = container(opaque(self.drawer_sheet()))
            .id(DRAWER)
            .width(f32::from(kit.metrics().sidebar.width));
        stack![
            workspace,
            animate(opaque(shade), fade, Effect::Fade),
            animate(sheet, fade, Effect::Slide)
        ]
        .into()
    }

    fn drawer_sheet(&self) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let sizes = &kit.metrics().drawer;
        let entry = |icon, label, dialog, enabled: bool| {
            self.drawer_line(
                icon,
                label,
                c.text_muted,
                space::horizontal().width(0).into(),
            )
            .on_press_maybe(enabled.then(|| leave(Action::Show(dialog))))
            .look(kit, Look::Row)
        };
        let dark = self.mode() == appearance::Preference::Dark;
        let night = kit.toggle(
            dark,
            Some(Action::Appearance(if dark {
                appearance::Preference::Light
            } else {
                appearance::Preference::Dark
            })),
        );
        let divider = rgb(match self.mode() {
            appearance::Preference::Aqua => chat_theme::Rgb(0xb5b5b5),
            appearance::Preference::Platinum => chat_theme::Rgb(0x555555),
            _ => c.border,
        });
        let content = column![
            self.drawer_account(),
            container(space::horizontal().height(1))
                .width(Fill)
                .style(move |_| container::background(divider)),
            space::vertical().height(f32::from(sizes.divider_gap)),
            entry(icon!("contacts"), "好友", Dialog::Friends, true),
            entry(icon!("groups"), "群聊", Dialog::Groups, true),
            entry(icon!("bookmark"), "收藏", Dialog::Bookmarks, self.connected),
            entry(icon!("settings"), "设置", Dialog::Settings, true),
            space::vertical(),
            self.drawer_line(icon!("moon"), "夜间模式", c.text, night),
        ]
        .padding(margins(sizes.margins))
        .width(Fill);
        let edge = container(space::vertical())
            .width(1)
            .height(Fill)
            .style(move |_| container::background(rgb(c.border)));
        container(row![content, edge])
            .height(Fill)
            .style(move |_| container::background(rgb(c.surface)))
            .into()
    }

    fn drawer_line<'a>(
        &self,
        icon: Glyph,
        label: &'a str,
        ink: chat_theme::Rgb,
        trailing: Ui<'a>,
    ) -> crate::kit::Press<'a> {
        let kit = self.kit();
        let sizes = &kit.metrics().drawer;
        let line = row![
            kit.quiet_glyph(icon, kit.metrics().icon.action),
            container(kit.tinted(label, Size::Body, ink)).width(Fill),
            trailing
        ]
        .spacing(f32::from(sizes.row_spacing))
        .align_y(Center);
        press(container(line).center_y(Fill))
            .width(Fill)
            .height(f32::from(sizes.row_height))
            .padding(margins(sizes.row_margins))
    }

    fn drawer_account(&self) -> Ui<'_> {
        use appearance::Preference::{Aqua, Platinum, Xp};
        let kit = self.kit();
        let c = kit.colors();
        let sizes = &kit.metrics().drawer;
        let mode = self.mode();
        let username = self.account.username.as_str();
        let shown = match self.sidebar.nickname.as_str() {
            "" => username,
            nickname => nickname,
        };
        let (name_ink, user_ink) = match mode {
            Xp => (iced::Color::WHITE, iced::Color::WHITE),
            Aqua => (iced::Color::BLACK, iced::color!(0x4d4d4d)),
            Platinum => (iced::Color::BLACK, iced::color!(0x333333)),
            _ => (rgb(c.text), rgb(c.text_secondary)),
        };
        let mut labels = column![kit.semibold(shown, Size::Large).color(name_ink)].width(Fill);
        if !username.is_empty() && username != shown {
            labels = labels.push(kit.text(format!("@{username}"), Size::Meta).color(user_ink));
        }
        let content = row![self.user_avatar(shown, self.user, sizes.avatar), labels]
            .spacing(f32::from(sizes.identity_spacing))
            .align_y(Center);
        let account = press(container(content).center_y(Fill))
            .width(Fill)
            .height(self.header_height() - 1.)
            .padding(margins(sizes.identity_margins))
            .on_press_maybe((self.user > 0).then(|| leave(Action::Show(Dialog::Profile))));
        let Some((idle, hovered, line)) = strip(mode) else {
            return account.look(kit, Look::Row).into();
        };
        let line_height = if mode == Xp { 2. } else { 1. };
        let account = account.paint(move |status, _| Face {
            background: Some(if status == Status::Hovered {
                hovered
            } else {
                idle
            }),
            ..Face::default()
        });
        let line = container(space::horizontal().height(line_height))
            .width(Fill)
            .style(move |_| container::background(line));
        stack![account, container(line).align_bottom(Fill)].into()
    }
}

fn leave(action: Action) -> Action {
    Action::Sidebar(SidebarAction::Leave(Box::new(action)))
}

/// 经典主题中账号一栏的底色、悬停底色和下边线。
fn strip(mode: appearance::Preference) -> Option<(Background, Background, iced::Color)> {
    use iced::{Degrees, color, gradient::Linear};
    let fill = |stops: &[(f32, iced::Color)]| {
        let mut fill = Linear::new(Degrees(180.));
        for &(at, color) in stops {
            fill = fill.add_stop(at, color);
        }
        Background::from(fill)
    };
    Some(match mode {
        appearance::Preference::Xp => (
            fill(&[
                (0., color!(0x3c8cf6)),
                (0.12, color!(0x1462dd)),
                (1., color!(0x0a4fc4)),
            ]),
            fill(&[
                (0., color!(0x5aa0f8)),
                (0.12, color!(0x2a74e6)),
                (1., color!(0x155bd0)),
            ]),
            color!(0xe59700),
        ),
        appearance::Preference::Aqua => (
            fill(&[(0., color!(0xe6e6e6)), (1., color!(0xcfcfcf))]),
            fill(&[(0., color!(0xededed)), (1., color!(0xd9d9d9))]),
            color!(0x8f8f8f),
        ),
        appearance::Preference::Platinum => (
            fill(&[(0., color!(0xeeeeee)), (1., color!(0xd4d4d4))]),
            fill(&[(0., color!(0xf4f4f4)), (1., color!(0xdddddd))]),
            color!(0x555555),
        ),
        _ => return None,
    })
}
