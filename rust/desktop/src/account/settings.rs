use super::*;
use crate::chat::Backdrop;
use crate::kit::Face;
use crate::media::MediaAction;
use chat_theme::Background;
use iced::widget::{canvas, column};

const SCROLL: &str = "settings";
const WIDTH: f32 = 480.;
const HEIGHT: f32 = 530.;
/// 「退出登录」与上面条目之间多出的距离。
const LOGOUT_GAP: f32 = 6.;
const TILE: iced::Size = iced::Size::new(73., 80.);
const PICTURE: iced::Size = iced::Size::new(58., 40.);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    Notifications,
    Appearance,
    Window,
}

impl From<Page> for Action {
    fn from(page: Page) -> Self {
        AccountAction::Page(page).into()
    }
}

impl App {
    /// 从设置的子页面回到首页，已经在首页时返回 None。
    pub(crate) fn leave_settings_page(&mut self) -> Option<Task<Action>> {
        let inside = self.dialog() == Some(&Dialog::Settings) && self.account.page != Page::Home;
        inside.then(|| self.show_settings_page(Page::Home))
    }

    /// 每一页从头开始显示，不沿用上一页的滚动位置。
    pub(super) fn show_settings_page(&mut self, page: Page) -> Task<Action> {
        self.account.page = page;
        operation::snap_to(SCROLL, operation::RelativeOffset::START)
    }

    pub(super) fn settings_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().setting;
        let (title, rows) = match self.account.page {
            Page::Home => ("设置", self.home_page()),
            Page::Notifications => ("通知", self.notification_page()),
            Page::Appearance => ("外观与聊天", self.appearance_page()),
            Page::Window => ("桌面与窗口", self.window_page()),
        };
        let back =
            (self.account.page != Page::Home).then(|| (Page::Home.into(), "返回设置首页 (Esc)"));
        let page = column(rows)
            .spacing(f32::from(sizes.page_spacing))
            .padding(margins(sizes.page_margins))
            .width(Fill);
        let content = column![
            kit.titled(title, back, "关闭设置"),
            kit.scroll(page).id(SCROLL).height(Fill)
        ];
        kit.dialog_box(content, WIDTH, HEIGHT)
    }

    fn home_page(&self) -> Vec<Ui<'_>> {
        let kit = self.kit();
        let entry = |icon, label, action: Action, enabled: bool| -> Ui<'_> {
            kit.entry(Line::new(icon, label, enabled.then_some(action)))
                .into()
        };
        let show = |icon, label, dialog, enabled| entry(icon, label, Action::Show(dialog), enabled);
        let logout = kit
            .entry(Line {
                danger: true,
                chevron: false,
                ..Line::new(
                    icon!("logout"),
                    "退出登录",
                    Some(closing::Event::AskLogout.into()),
                )
            })
            .look(kit, Look::Logout);
        vec![
            self.account_button(),
            show(
                icon!("shield"),
                "账号安全与登录设备",
                Dialog::Sessions,
                self.connected,
            ),
            show(icon!("chat"), "机器人", Dialog::Bots, self.connected),
            show(icon!("ban"), "黑名单", Dialog::Blocked, true),
            entry(icon!("bell"), "通知", Page::Notifications.into(), true),
            entry(
                icon!("palette"),
                "外观与聊天",
                Page::Appearance.into(),
                true,
            ),
            entry(icon!("monitor"), "桌面与窗口", Page::Window.into(), true),
            container(logout)
                .padding(iced::Padding::ZERO.top(LOGOUT_GAP))
                .into(),
        ]
    }

    fn account_button(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().setting;
        let username = self.account.username.as_str();
        let shown = if username.is_empty() {
            "未登录"
        } else {
            username
        };
        // 两行文字平分头像高度中多出的部分。
        let gap = f32::from(sizes.identity_text_spacing);
        let lines = kit.line(Size::Large) + gap + kit.line(Size::Meta);
        let spare = ((f32::from(sizes.account_avatar) - lines) / 4.).max(0.);
        let labels = column![
            container(kit.semibold(shown, Size::Large)).padding([spare, 0.]),
            container(kit.secondary("我的账号", Size::Meta))
                .padding(iced::Padding::from([spare, 0.]).bottom(spare + 2.))
        ]
        .spacing(gap);
        let content = row![
            self.avatar_sized(shown, self.user, false, sizes.account_avatar),
            labels
        ]
        .spacing(f32::from(sizes.identity_spacing))
        .align_y(Center);
        press(container(content).center_y(Fill))
            .width(Fill)
            .height(f32::from(sizes.account_min_height))
            .padding(margins(sizes.identity_margins))
            .on_press_maybe((self.user > 0).then_some(Action::Show(Dialog::Profile)))
            .look(kit, Look::Item)
            .into()
    }

    fn notification_page(&self) -> Vec<Ui<'_>> {
        let kit = self.kit();
        let choice = self.media.notices().preferences();
        let toggle = |action: MediaAction| Some(Action::Media(action));
        vec![
            kit.check_row(
                "启用桌面通知",
                choice.enabled,
                toggle(MediaAction::Notifications(!choice.enabled)),
            ),
            kit.check_row(
                "显示消息预览",
                choice.preview,
                toggle(MediaAction::Preview(!choice.preview)).filter(|_| choice.enabled),
            ),
            kit.secondary(
                "关闭消息预览后，通知仅显示 Chat 和“收到新消息”，不显示发送者、会话名称或消息内容。系统是否显示通知取决于桌面通知支持。",
                Size::Meta,
            )
            .into(),
        ]
    }

    fn appearance_page(&self) -> Vec<Ui<'_>> {
        let kit = self.kit();
        let heading = |label| -> Ui<'_> {
            passage(kit, label, Size::Body)
                .font(kit.semibold_font())
                .color(rgb(kit.colors().text_secondary))
                .into()
        };
        let hint = |text| -> Ui<'_> { kit.secondary(text, Size::Meta).into() };
        let themes = appearance::Preference::ALL
            .map(|theme| (theme.label().to_owned(), Action::Appearance(theme)));
        let scales = UiScale::ALL.map(|scale| (scale.to_string(), Action::Scale(scale)));
        let scale = UiScale::ALL
            .iter()
            .position(|scale| *scale == self.next_scale)
            .unwrap_or_default();
        let gap = f32::from(kit.metrics().setting.page_spacing);
        let tiles = Background::ALL.map(|choice| self.background_tile(choice));
        vec![
            heading("外观主题"),
            kit.combo(themes.into(), self.appearance.index()),
            heading("界面缩放（重启后生效）"),
            kit.combo(scales.into(), scale),
            heading("聊天背景"),
            row(tiles).spacing(gap).into(),
            kit.check_row(
                "按 Ctrl+Enter 发送消息",
                self.control_enter,
                Some(Action::ControlEnter(!self.control_enter)),
            ),
            hint("聊天窗口：Ctrl+Shift+F 打开高级搜索，Ctrl+F 搜索当前会话。"),
            hint("默认按 Enter 发送，Shift+Enter 换行。启用后按 Ctrl+Enter 发送，Enter 换行。"),
            kit.check_row(
                "减少动态效果",
                self.reduce_motion,
                Some(Action::ReduceMotion(!self.reduce_motion)),
            ),
            hint("关闭弹窗、侧栏和滚动的过渡动画。系统开启减少动态效果时也会自动关闭。"),
        ]
    }

    fn background_tile(&self, choice: Background) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let chosen = self.background == choice;
        let pattern = self
            .wallpaper
            .pattern(choice, kit.skin, |width, height, pixels| {
                iced::widget::image::Handle::from_rgba(width, height, pixels)
            });
        let picture: Ui<'_> = match pattern {
            // 图案比预览大，只有 stack 的上层会裁剪图片。
            Some(pattern) => stack![
                space::horizontal(),
                canvas(Backdrop(pattern)).width(Fill).height(Fill)
            ]
            .width(PICTURE.width)
            .height(PICTURE.height)
            .clip(true)
            .into(),
            None => container(space::horizontal())
                .width(PICTURE.width)
                .height(PICTURE.height)
                .style(move |_| container::background(rgb(c.canvas)))
                .into(),
        };
        let label = if chosen {
            kit.semibold(choice.label(), Size::Body).color(rgb(c.link))
        } else {
            kit.text(choice.label(), Size::Body)
        };
        let radius = kit.metrics().radius.medium;
        press(container(column![picture, label].spacing(3).align_x(Center)).center(Fill))
            .width(TILE.width)
            .height(TILE.height)
            .on_press(Action::Background(choice))
            .paint(move |status, focused| Face {
                background: (status != crate::kit::Status::Idle)
                    .then(|| rgb(c.canvas_hover).into()),
                border: iced::border::rounded(radius)
                    .width(2)
                    .color(rgb(if chosen || focused {
                        c.accent
                    } else {
                        c.border
                    })),
                ..Face::default()
            })
            .into()
    }

    fn window_page(&self) -> Vec<Ui<'_>> {
        let kit = self.kit();
        let on = self.desktop.close_to_tray();
        let available = self.desktop.tray_available();
        let toggle = Action::Media(MediaAction::CloseToTray(!on));
        let mut rows = vec![
            kit.check_row("关闭窗口时最小化到托盘", on, available.then_some(toggle)),
            kit.secondary(
                "启用后可从托盘重新打开窗口，或从托盘菜单退出应用。",
                Size::Meta,
            )
            .into(),
        ];
        if !available {
            rows.push(
                kit.secondary(
                    "当前桌面没有可用的系统托盘，关闭窗口将退出应用。",
                    Size::Meta,
                )
                .into(),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_returns_to_the_home_page_and_reopening_starts_there() {
        let mut app = App {
            user: 1,
            ..App::default()
        };
        let _ = app.update(Action::Show(Dialog::Settings));
        let _ = app.update(Page::Window.into());
        let _ = app.update(Action::Escape);
        assert_eq!(app.account.page, Page::Home);
        assert_eq!(app.dialog(), Some(&Dialog::Settings));
        let _ = app.update(Page::Appearance.into());
        let _ = app.update(Action::Close);
        assert!(app.in_chat());
        let _ = app.update(Action::Show(Dialog::Settings));
        assert_eq!(app.account.page, Page::Home);
    }
}
