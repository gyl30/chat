use super::*;
use crate::kit::{Cap, icon};
use crate::view::*;
use iced::{
    Center, Fill, Length, Point, Size, mouse,
    widget::{column, container, mouse_area, row, space, stack},
    window::{self, Direction},
};

const SYSTEM_BAR: bool = cfg!(target_os = "macos");

fn sizes() -> &'static chat_theme::Window {
    &chat_theme::Preference::Light.theme(false).metrics.window
}

pub fn login_size() -> Size {
    let m = sizes();
    Size::new(m.login_width.into(), m.login_height.into())
}

fn login_gradient(colors: &chat_theme::Colors, height: f32) -> Ui<'static> {
    use iced::widget::image;

    let height = (height * UiScale::factor()).round().max(1.) as u32;
    let top = colors.selected;
    let bottom = colors.canvas;
    // Qt 的垂直渐变以 8 位小数索引 1024 个色阶，两个色标分别按 16 位通道加权。
    let step = 1023 * 256 / height;
    let mut pixels = Vec::with_capacity(height as usize * 4);
    for y in 0..height {
        let slot = (step * y + step / 2 + 128) / 256;
        let weight = (((slot as f32 + 0.5) / (0.42 * 1024.)) * 256.)
            .round()
            .min(256.) as u32;
        for (a, b) in top.channels().into_iter().zip(bottom.channels()) {
            let start = u32::from(a) * 257 * (256 - weight) / 256;
            let end = u32::from(b) * 257 * weight / 256;
            pixels.push(((start + end + 128) / 257) as u8);
        }
        pixels.push(255);
    }
    image(image::Handle::from_rgba(1, height, pixels))
        .width(Fill)
        .height(Fill)
        .content_fit(iced::ContentFit::Fill)
        .filter_method(image::FilterMethod::Nearest)
        .into()
}

fn application_icon() -> Option<window::Icon> {
    const SIDE: u32 = 128;
    let svg = include_bytes!("../../../qt/resources/app/chat.svg");
    window::icon::from_rgba(chat_theme::icon_pixels(svg, SIDE, None), SIDE, SIDE).ok()
}

pub fn settings() -> window::Settings {
    let size = login_size();
    window::Settings {
        size,
        min_size: Some(size * UiScale::factor()),
        decorations: SYSTEM_BAR,
        exit_on_close_request: false,
        position: window::Position::Centered,
        icon: application_icon(),
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: chat_ui_media::desktop::APPLICATION.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Control {
    Drag,
    Resize(Direction),
    Minimize,
    Maximize,
    Close,
}

impl Control {
    pub fn perform(self, id: window::Id) -> Task<Action> {
        match self {
            Self::Drag => window::drag(id),
            Self::Resize(direction) => window::drag_resize(id, direction),
            Self::Minimize => window::minimize(id, true),
            Self::Maximize => window::toggle_maximize(id),
            Self::Close => iced::exit(),
        }
    }
}

fn edge(direction: Direction, width: Length, height: Length) -> Ui<'static> {
    use Direction::*;
    let cursor = match direction {
        North | South => mouse::Interaction::ResizingVertically,
        East | West => mouse::Interaction::ResizingHorizontally,
        NorthWest | SouthEast => mouse::Interaction::ResizingDiagonallyDown,
        NorthEast | SouthWest => mouse::Interaction::ResizingDiagonallyUp,
    };
    mouse_area(space::horizontal().width(width).height(height))
        .interaction(cursor)
        .on_press(Action::Frame(Control::Resize(direction)))
        .into()
}

/// 四边的拖动条。四角沿两条边各延长圆角的长度。
fn resize_edges(width: u16, radius: u16) -> Ui<'static> {
    use Direction::*;
    let w = Length::Fixed(width.into());
    let long = Length::Fixed((width + radius).into());
    let rest = Length::Fixed(radius.into());
    let side = |top, middle, bottom| {
        column![
            edge(top, w, rest),
            edge(middle, w, Fill),
            edge(bottom, w, rest)
        ]
    };
    column![
        row![
            edge(NorthWest, long, w),
            edge(North, Fill, w),
            edge(NorthEast, long, w)
        ],
        row![
            side(NorthWest, West, SouthWest),
            space::horizontal(),
            side(NorthEast, East, SouthEast)
        ]
        .height(Fill),
        row![
            edge(SouthWest, long, w),
            edge(South, Fill, w),
            edge(SouthEast, long, w)
        ]
    ]
    .into()
}

impl App {
    pub fn with_window(&self, run: impl FnOnce(window::Id) -> Task<Action>) -> Task<Action> {
        self.main_window.map_or_else(Task::none, run)
    }

    /// 在登录页和聊天页之间切换窗口大小，左上角不动，放不下时缩小并移回屏幕内。
    pub fn switch_page(&self) -> Task<Action> {
        let login = self.user == 0;
        self.with_window(|id| {
            let m = sizes();
            let (target, least) = if login {
                (login_size(), login_size())
            } else {
                (
                    Size::new(m.chat_width.into(), m.chat_height.into()),
                    Size::new(m.chat_min_width.into(), m.chat_min_height.into()),
                )
            };
            window::monitor_size(id).then(move |screen| {
                window::position(id).then(move |origin| {
                    let target = screen.map_or(target, |screen| fit(target, least, screen));
                    let mut updates = window::maximize(id, false)
                        .chain(window::set_min_size(id, Some(least)))
                        .chain(window::resize(id, target));
                    if let Some(origin) = origin
                        && let Some(screen) = screen
                        && let Some(moved) = inside(origin, target, screen)
                    {
                        updates = updates.chain(window::move_to(id, moved));
                    }
                    updates
                })
            })
        })
    }

    pub fn header<'a>(&self, content: impl Into<Ui<'a>>) -> Ui<'a> {
        self.strip(content, self.header_height())
    }

    /// 底部有分隔线的横条，经典主题下带渐变。
    pub fn strip<'a>(&self, content: impl Into<Ui<'a>>, height: f32) -> Ui<'a> {
        let face = self.kit().header_face(self.skin().colors.chat_title_bar);
        kit::press(container(content).center_y(Fill))
            .width(Fill)
            .height(height)
            .skip_focus()
            .paint(move |_, _| face)
            .into()
    }

    /// 窗口的圆角，最大化时恢复直角。
    #[cfg(target_os = "linux")]
    pub fn round_window(&self) -> Task<Action> {
        let radius = f32::from(self.skin().metrics.window.radius);
        let radius = if self.maximized { 0. } else { radius };
        let width = self.window.width;
        self.with_window(|id| {
            window::run(id, move |handle| {
                chat_ui_media::desktop::round_window(handle, width, radius);
            })
            .discard()
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn round_window(&self) -> Task<Action> {
        Task::none()
    }

    pub fn frame<'a>(&'a self, body: Ui<'a>) -> Ui<'a> {
        let login = self.user == 0;
        let mode = self.mode();
        let mut content = column![];
        if !SYSTEM_BAR || login {
            content = content.push(self.title_bar());
        }
        let window = container(content.push(body)).width(Fill).height(Fill);
        let mut frame = if login
            && matches!(
                mode,
                appearance::Preference::Light | appearance::Preference::Dark
            ) {
            stack![
                login_gradient(&self.skin().colors, self.window.height),
                window
            ]
        } else {
            stack![window.style(move |theme| {
                let colors = &skin(theme).colors;
                container::background(rgb(if login { colors.panel } else { colors.canvas }))
            })]
        };
        if !SYSTEM_BAR && !self.maximized {
            let sizes = &self.skin().metrics.window;
            frame = frame.push(resize_edges(sizes.resize_border, sizes.radius));
        }
        if let Some(panel) = self.panel_layer() {
            frame = frame.push(panel);
        }
        if let Some(menu) = self.popup_layer() {
            frame = frame.push(menu);
        }
        if let Some(toast) = self.toast_layer() {
            frame = frame.push(toast);
        }
        kit::track(frame)
    }

    fn title_bar(&self) -> Ui<'static> {
        let login = self.user == 0;
        let kit = self.kit();
        let m = &kit.metrics().title_bar;
        let button = |cap, icon, hint, action| -> Ui<'static> {
            let color = match cap {
                Cap::Tool => kit.colors().text_secondary,
                _ => kit.colors().title_bar_icon,
            };
            let glyph = kit.glyph(icon, m.icon, rgb(color));
            let button = kit::press(container(glyph).center(Fill))
                .width(f32::from(m.button_width))
                .height(f32::from(m.height))
                .skip_focus()
                .on_press(action)
                .paint(move |status, _| kit.cap_face(cap, status));
            kit.tooltip(button, hint)
        };
        let close = || {
            button(
                Cap::Close,
                icon!("close"),
                "关闭",
                Action::Frame(Control::Close),
            )
        };
        let mut left = row![];
        let mut right = row![];
        if login {
            let gear = button(
                Cap::Tool,
                icon!("settings"),
                "服务器设置",
                account::TOGGLE_SERVER.into(),
            );
            let selected = rgb(kit.colors().selected);
            let open = self.account.server_options;
            right = right.push(container(gear).style(move |_| container::Style {
                background: open.then(|| selected.into()),
                ..container::Style::default()
            }));
        }
        if !SYSTEM_BAR {
            if m.close_left {
                left = left.push(close());
            }
            let mut controls = row![button(
                Cap::Minimize,
                icon!("window-minimize"),
                "最小化",
                Action::Frame(Control::Minimize),
            )];
            if !login {
                let (icon, hint) = if self.maximized {
                    (icon!("window-restore"), "还原")
                } else {
                    (icon!("window-maximize"), "最大化")
                };
                controls = controls.push(button(
                    Cap::Maximize,
                    icon,
                    hint,
                    Action::Frame(Control::Maximize),
                ));
            }
            if m.controls_left {
                left = left.push(controls);
            } else {
                right = right.push(controls);
            }
            if !m.close_left {
                right = right.push(close());
            }
        }
        let mut line = row![left].align_y(Center);
        if m.center_title {
            line = line.push(space::horizontal());
        }
        if m.show_title {
            line = line.push(kit.window_title("Chat"));
        }
        let line = line
            .push(space::horizontal())
            .push(right)
            .padding(margins(m.margins));
        let mut drag = mouse_area(container(line).center_y(f32::from(m.height)));
        if !self.maximized {
            drag = drag.on_press(Action::Frame(Control::Drag));
        }
        if !login {
            drag = drag.on_double_click(Action::Frame(Control::Maximize));
        }
        let face = kit.window_bar_face(login);
        kit::press(drag)
            .width(Fill)
            .skip_focus()
            .paint(move |_, _| face)
            .into()
    }
}

/// 超出屏幕的边改为屏幕的九成，但不小于窗口的最小尺寸。
fn fit(target: Size, least: Size, screen: Size) -> Size {
    let side = |target: f32, least: f32, screen: f32| {
        if target > screen {
            (screen * 0.9).max(least)
        } else {
            target
        }
    };
    Size::new(
        side(target.width, least.width, screen.width),
        side(target.height, least.height, screen.height),
    )
}

/// 窗口超出屏幕右边或下边时应移到的位置。只知道屏幕的大小，因此不处理其他屏幕上的窗口。
fn inside(origin: Point, size: Size, screen: Size) -> Option<Point> {
    let on_screen =
        (0. ..screen.width).contains(&origin.x) && (0. ..screen.height).contains(&origin.y);
    let moved = Point::new(
        origin.x.min(screen.width - size.width).max(0.),
        origin.y.min(screen.height - size.height).max(0.),
    );
    (on_screen && moved != origin).then_some(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grown_window_stays_on_its_screen() {
        let screen = Size::new(1366., 768.);
        let chat = Size::new(1180., 760.);
        let least = Size::new(980., 640.);
        assert_eq!(fit(chat, least, screen), chat);
        let small = Size::new(1280., 720.);
        assert_eq!(fit(chat, least, small), Size::new(1180., 648.));
        assert_eq!(
            inside(Point::new(500., 120.), chat, screen),
            Some(Point::new(186., 8.))
        );
        assert_eq!(inside(Point::new(20., 4.), chat, screen), None);
        assert_eq!(inside(Point::new(2000., 100.), chat, screen), None);
    }
}
