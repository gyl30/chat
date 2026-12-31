use super::*;
use crate::kit::{Cap, icon};
use crate::view::*;
use iced::{
    Center, Fill, Length, Point, Size, gradient, mouse,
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

pub fn settings() -> window::Settings {
    let size = login_size();
    let limit = size * UiScale::factor();
    window::Settings {
        size,
        min_size: Some(limit),
        max_size: Some(limit),
        decorations: SYSTEM_BAR,
        exit_on_close_request: false,
        position: window::Position::Centered,
        ..Default::default()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Control {
    Drag,
    Resize(Direction),
    SystemMenu,
    Minimize,
    Maximize,
    Close,
}

impl Control {
    pub fn perform(self, id: window::Id) -> Task<Action> {
        match self {
            Self::Drag => window::drag(id),
            Self::Resize(direction) => window::drag_resize(id, direction),
            Self::SystemMenu => window::show_system_menu(id),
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

fn resize_edges(width: u16) -> Ui<'static> {
    use Direction::*;
    let w = Length::Fixed(width.into());
    column![
        row![
            edge(NorthWest, w, w),
            edge(North, Fill, w),
            edge(NorthEast, w, w)
        ],
        row![
            edge(West, w, Fill),
            space::horizontal(),
            edge(East, w, Fill)
        ],
        row![
            edge(SouthWest, w, w),
            edge(South, Fill, w),
            edge(SouthEast, w, w)
        ]
    ]
    .into()
}

impl App {
    pub fn with_window(&self, run: impl FnOnce(window::Id) -> Task<Action>) -> Task<Action> {
        self.main_window.map_or_else(Task::none, run)
    }

    /// 在登录页和聊天页之间切换窗口大小，窗口中心不动。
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
            window::size(id).then(move |size| {
                window::position(id).then(move |origin| {
                    let mut updates = window::maximize(id, false)
                        .chain(window::set_max_size(id, None))
                        .chain(window::set_min_size(id, Some(least)));
                    if let Some(origin) = origin {
                        let center = Point::new(
                            origin.x + (size.width - target.width) / 2.,
                            origin.y + (size.height - target.height) / 2.,
                        );
                        updates = updates.chain(window::move_to(id, center));
                    }
                    updates
                        .chain(window::resize(id, target))
                        .chain(window::set_max_size(id, login.then_some(target)))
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

    pub fn frame<'a>(&'a self, body: Ui<'a>) -> Ui<'a> {
        let login = self.user == 0;
        let mode = self.mode();
        let mut content = column![];
        if !SYSTEM_BAR || login {
            content = content.push(self.title_bar());
        }
        let window = container(content.push(body))
            .width(Fill)
            .height(Fill)
            .style(move |theme| {
                let colors = &skin(theme).colors;
                let bg = if login
                    && matches!(
                        mode,
                        appearance::Preference::Light | appearance::Preference::Dark
                    ) {
                    iced::Background::from(
                        gradient::Linear::new(iced::Degrees(180.))
                            .add_stop(0., rgb(colors.selected))
                            .add_stop(0.42, rgb(colors.canvas))
                            .add_stop(1., rgb(colors.canvas)),
                    )
                } else if login {
                    rgb(colors.panel).into()
                } else {
                    rgb(colors.canvas).into()
                };
                container::background(bg)
            });
        let mut frame = stack![window];
        if !SYSTEM_BAR && !login && !self.maximized {
            frame = frame.push(resize_edges(self.skin().metrics.window.resize_border));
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
            let glyph = kit.glyph(icon, m.icon, rgb(kit.colors().title_bar_icon));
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
            right = right.push(button(
                Cap::Tool,
                icon!("settings"),
                "服务器设置",
                Action::ServerOptions,
            ));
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
        let mut drag = mouse_area(container(line).center_y(f32::from(m.height)))
            .on_press(Action::Frame(Control::Drag))
            .on_right_press(Action::Frame(Control::SystemMenu));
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
