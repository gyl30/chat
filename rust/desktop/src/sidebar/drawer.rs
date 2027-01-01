//! 从左侧滑出的主菜单。
use super::*;
use crate::kit::{Effect, Fade, Glyph, STANDARD, animate, unfocus};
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
                enabled,
                label,
                c.text_muted,
                space::horizontal().width(0).into(),
            )
            .on_press_maybe(enabled.then(|| leave(Action::Show(dialog))))
            .look(kit, Look::Row)
            .hover_after_move()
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
        let drawer = kit.drawer_look();
        let content = column![
            self.drawer_account(),
            container(space::horizontal().height(1))
                .width(Fill)
                .style(move |_| container::background(drawer.divider)),
            space::vertical().height(f32::from(sizes.divider_gap)),
            entry(icon!("contacts"), "好友", Dialog::Friends, true),
            entry(icon!("groups"), "群聊", Dialog::Groups, true),
            entry(icon!("bookmark"), "收藏", Dialog::Bookmarks, self.connected),
            entry(icon!("settings"), "设置", Dialog::Settings, true),
            space::vertical(),
            self.drawer_line(icon!("moon"), true, "夜间模式", c.text, night),
        ]
        .padding(margins(sizes.margins))
        .width(Fill);
        let edge = container(space::vertical())
            .width(1)
            .height(Fill)
            .style(move |_| container::background(drawer.edge));
        container(row![content, edge])
            .height(Fill)
            .style(move |_| container::background(drawer.fill))
            .into()
    }

    fn drawer_line<'a>(
        &self,
        icon: Glyph,
        enabled: bool,
        label: &'a str,
        ink: chat_theme::Rgb,
        trailing: Ui<'a>,
    ) -> crate::kit::Press<'a> {
        let kit = self.kit();
        let sizes = &kit.metrics().drawer;
        let line = row![
            kit.glyph(
                icon,
                kit.metrics().icon.action,
                rgb(kit.icon_ink(kit.colors().navigation_icon, enabled))
            ),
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
        let kit = self.kit();
        let drawer = kit.drawer_look();
        let sizes = &kit.metrics().drawer;
        let username = self.account.username.as_str();
        let shown = match self.sidebar.nickname.as_str() {
            "" => username,
            nickname => nickname,
        };
        let mut labels = column![kit.semibold(shown, Size::Large).color(drawer.name)].width(Fill);
        if !username.is_empty() && username != shown {
            labels = labels.push(
                kit.text(format!("@{username}"), Size::Meta)
                    .color(drawer.username),
            );
        }
        let content = row![self.user_avatar(shown, self.user, sizes.avatar), labels]
            .spacing(f32::from(sizes.identity_spacing))
            .align_y(Center);
        let account = press(container(content).center_y(Fill))
            .width(Fill)
            .height(self.header_height() - 1.)
            .padding(margins(sizes.identity_margins))
            .on_press_maybe((self.user > 0).then(|| leave(Action::Show(Dialog::Profile))));
        let account = account.look(kit, Look::Account).hover_after_move();
        let Some((height, line)) = drawer.line else {
            return account.into();
        };
        let line = container(space::horizontal().height(height))
            .width(Fill)
            .style(move |_| container::background(line));
        stack![account, container(line).align_bottom(Fill)].into()
    }
}

fn leave(action: Action) -> Action {
    Action::Sidebar(SidebarAction::Leave(Box::new(action)))
}
