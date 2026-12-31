use super::*;
use crate::view::*;
use iced::{
    Center, Color, Fill, Length, Point, Size, gradient, mouse,
    widget::{button, column, container, mouse_area, row, space, stack, svg, text},
    window::{self, Direction},
};

const CHAT_SIZE: Size = Size::new(1080., 740.);
const CHAT_MIN: Size = Size::new(900., 600.);
const SYSTEM_BAR: bool = cfg!(target_os = "macos");

pub fn login_size() -> Size {
    let m = &chat_theme::Preference::Light.theme(false).metrics.window;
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

fn gradient(from: Color, to: Color) -> iced::Background {
    gradient::Linear::new(iced::Degrees(180.))
        .add_stop(0., from)
        .add_stop(1., to)
        .into()
}

fn control_face(mode: appearance::Preference, action: &Action) -> (f32, f32, container::Style) {
    use appearance::Preference::*;
    let (horizontal, vertical, radius, border, top, bottom) = match mode {
        Aqua => {
            let (edge, top, bottom) = match action {
                Action::Frame(Control::Minimize) => (0xa97a1c, 0xc98e12, 0xfff0a8),
                Action::Frame(Control::Maximize) => (0x4e8a2c, 0x4c9a26, 0xd6f7b0),
                Action::Frame(Control::Close) => (0xa8352b, 0xc2301f, 0xffb9a8),
                _ => (0x8a8a8a, 0x9c9c9c, 0xf4f4f4),
            };
            (3., 4., 7, edge, top, bottom)
        }
        Xp if matches!(action, Action::Frame(Control::Close)) => {
            (1., 3., 3, 0xffffff, 0xee9c80, 0xb53a13)
        }
        Xp => (1., 3., 3, 0xffffff, 0x7daaf8, 0x1c4fc9),
        Platinum => (4., 5., 0, 0x333333, 0xffffff, 0x9a9a9a),
        _ => return (0., 0., container::Style::default()),
    };
    let color = |value| rgb(chat_theme::Rgb(value));
    let face = container::background(gradient(color(top), color(bottom)))
        .border(iced::border::rounded(radius).width(1).color(color(border)));
    (horizontal, vertical, face)
}

impl App {
    pub fn with_window(&self, run: impl FnOnce(window::Id) -> Task<Action>) -> Task<Action> {
        self.main_window.map_or_else(Task::none, run)
    }

    /// 在登录页和聊天页之间切换窗口大小，窗口中心不动。
    pub fn switch_page(&self) -> Task<Action> {
        let login = self.user == 0;
        self.with_window(|id| {
            let target = if login { login_size() } else { CHAT_SIZE };
            window::size(id).then(move |size| {
                window::position(id).then(move |origin| {
                    let mut updates = window::maximize(id, false)
                        .chain(window::set_max_size(id, None))
                        .chain(window::set_min_size(
                            id,
                            Some(if login { target } else { CHAT_MIN }),
                        ));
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
        use appearance::Preference::*;
        let [start, end] = self.skin().header;
        let border = match self.mode() {
            Aqua => iced::color!(0x8f8f8f),
            Platinum => iced::color!(0x777777),
            _ => rgb(self.skin().colors.border),
        };
        let bar = container(content)
            .width(Fill)
            .center_y(height)
            .style(move |_| {
                if start == end {
                    container::background(rgb(start))
                } else {
                    container::background(gradient(rgb(start), rgb(end)))
                }
            });
        let line = container(space::horizontal())
            .height(1)
            .style(move |_| container::background(border));
        stack![bar, container(line).align_bottom(Fill)].into()
    }

    pub fn frame<'a>(&'a self, body: Ui<'a>) -> Ui<'a> {
        let login = self.user == 0;
        let mode = self.mode();
        let mut content = column![];
        if !SYSTEM_BAR || login {
            content = content.push(self.title_bar(mode));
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

    fn title_bar(&self, mode: appearance::Preference) -> Ui<'static> {
        use appearance::Preference::*;
        let login = self.user == 0;
        let m = &self.skin().metrics.title_bar;
        let bar = |action: Action, bytes: &'static [u8]| {
            let close = matches!(action, Action::Frame(Control::Close));
            let side = f32::from(m.icon);
            let icon = svg(svg::Handle::from_memory(bytes))
                .width(side)
                .height(side)
                .style(move |theme, _| svg::Style {
                    color: Some(rgb(skin(theme).colors.title_bar_icon)),
                });
            let (x, y, face) = control_face(mode, &action);
            let cap = container(icon)
                .center_x(f32::from(m.button_width) - 2. * x)
                .center_y(f32::from(m.height) - 2. * y)
                .style(move |_| face);
            button(
                container(cap)
                    .center_x(f32::from(m.button_width))
                    .center_y(f32::from(m.height)),
            )
            .padding(0)
            .on_press(action)
            .style(move |t, status| {
                let c = &skin(t).colors;
                let background = match status {
                    button::Status::Hovered | button::Status::Pressed if close => {
                        Some(rgb(c.danger_soft).into())
                    }
                    button::Status::Hovered | button::Status::Pressed => {
                        Some(rgb(c.text).scale_alpha(0.12).into())
                    }
                    _ => None,
                };
                button::Style {
                    background,
                    ..Default::default()
                }
            })
        };
        let mut left = row![];
        let mut right = row![];
        let close = || {
            bar(
                Action::Frame(Control::Close),
                include_bytes!("../../../qt/resources/icons/close.svg"),
            )
        };
        if login {
            right = right.push(bar(
                Action::ServerOptions,
                include_bytes!("../../../qt/resources/icons/settings.svg"),
            ));
        }
        if !SYSTEM_BAR {
            if m.close_left {
                left = left.push(close());
            }
            let mut controls = row![bar(
                Action::Frame(Control::Minimize),
                include_bytes!("../../../qt/resources/icons/window-minimize.svg")
            )];
            if !login {
                controls = controls.push(bar(
                    Action::Frame(Control::Maximize),
                    if self.maximized {
                        include_bytes!("../../../qt/resources/icons/window-restore.svg")
                    } else {
                        include_bytes!("../../../qt/resources/icons/window-maximize.svg")
                    },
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
        let mut strip = row![left];
        if m.show_title && !m.center_title {
            let font = &self.skin().metrics.font;
            strip = strip.push(
                text("Chat")
                    .size(f32::from(font.title))
                    .font(appearance::semibold(font))
                    .color(Color::WHITE),
            );
        }
        let mut surface = stack![
            strip
                .push(space::horizontal())
                .push(right)
                .padding(margins(m.margins))
                .align_y(Center)
        ];
        if m.show_title && m.center_title {
            let font = &self.skin().metrics.font;
            let title = container(
                text("Chat")
                    .color(rgb(self.skin().title_ink))
                    .size(f32::from(font.title))
                    .font(if mode == Aqua {
                        appearance::text_font(font)
                    } else {
                        appearance::semibold(font)
                    }),
            )
            .padding([0, 8])
            .style(move |theme| {
                if mode == Platinum {
                    container::background(rgb(skin(theme).colors.chat_title_bar))
                } else {
                    container::Style::default()
                }
            });
            surface = surface.push(container(title).center(Fill));
        }
        let mut drag = mouse_area(surface.height(f32::from(m.height)))
            .on_press(Action::Frame(Control::Drag))
            .on_right_press(Action::Frame(Control::SystemMenu));
        if !login {
            drag = drag.on_double_click(Action::Frame(Control::Maximize));
        }
        if login && !m.show_title {
            return drag.into();
        }
        let background = column(self.skin().title_strip.iter().map(|&shade| {
            container(space::horizontal())
                .height(1)
                .style(move |_| container::background(rgb(shade)))
                .into()
        }));
        stack![background, drag].height(f32::from(m.height)).into()
    }
}
