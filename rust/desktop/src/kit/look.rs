use super::{
    Glyph, Kit, Status,
    skin::{self, Button, Glow, Skin},
};
use crate::appearance::rgb;
use chat_theme::Rgb;
use iced::{
    Background, Border, Color, Point, Rectangle, Renderer, Size,
    advanced::{
        Renderer as _,
        renderer::Quad,
        svg::{Handle, Renderer as _, Svg},
    },
    border,
    widget::container,
};

/// 控件某一刻的外观。
#[derive(Clone, Copy, Debug, Default)]
pub struct Face {
    pub background: Option<Background>,
    pub text: Option<Color>,
    pub border: Border,
    /// 上、右、下、左四边各一像素的线，颜色与边框不同的边才画。
    pub sides: Option<[Color; 4]>,
    pub art: Option<Art>,
    /// 图形与控件边界之间的水平和垂直留白。
    pub margin: (f32, f32),
}

/// 线性渐变画不出的图案。
#[derive(Clone, Copy, Debug)]
pub enum Art {
    Vertical(skin::Stops),
    Stripes(Color, Color),
    Glow(Glow),
    Icon(Glyph, f32, Color),
}

impl Face {
    pub(super) fn edged(self, sides: [Color; 4]) -> Self {
        Self {
            sides: Some(sides),
            ..self
        }
    }

    pub(super) fn striped(self, first: Color, second: Color) -> Self {
        Self {
            art: Some(Art::Stripes(first, second)),
            ..self
        }
    }

    pub(super) fn glowing(self, glow: Glow) -> Self {
        Self {
            art: Some(Art::Glow(glow)),
            ..self
        }
    }

    /// 在正中画一个图标，用于勾选框的对勾。
    pub(super) fn icon(self, icon: Glyph, side: f32, color: Color) -> Self {
        Self {
            art: Some(Art::Icon(icon, side, color)),
            ..self
        }
    }

    fn inset(self, x: f32, y: f32) -> Self {
        Self {
            margin: (x, y),
            ..self
        }
    }

    /// 四边统一换成一种颜色，用于焦点和悬停。
    pub(super) fn outlined(self, color: Color) -> Self {
        Self {
            border: self.border.color(color),
            sides: None,
            ..self
        }
    }

    /// 没有图案和双色边框时可以直接作为容器样式。
    pub(super) fn container(self) -> container::Style {
        container::Style {
            background: self.background,
            text_color: self.text,
            border: self.border,
            ..container::Style::default()
        }
    }

    pub(super) fn draw(self, renderer: &mut Renderer, bounds: Rectangle) {
        let (x, y) = self.margin;
        let bounds = bounds.shrink([y, x]);
        if let Some(Art::Glow(glow)) = self.art {
            let picture = Svg::new(glow_picture(&glow, self.border, bounds.size()));
            renderer.draw_svg(picture, bounds, bounds);
            return;
        }
        if self.background.is_some() || self.border.width > 0. {
            renderer.fill_quad(
                Quad {
                    bounds,
                    border: self.border,
                    ..Quad::default()
                },
                self.background.unwrap_or(Color::TRANSPARENT.into()),
            );
        }
        let mut line = |x, y, width, height, color: Color| {
            let bounds = Rectangle::new(Point::new(x, y), Size::new(width, height));
            let quad = Quad {
                bounds,
                ..Quad::default()
            };
            renderer.fill_quad(quad, color);
        };
        if let Some(Art::Vertical(stops)) = self.art
            && crate::UiScale::factor() == 1.
            && bounds.height.fract() == 0.
        {
            let radius = self.border.radius;
            let inset = radius
                .top_left
                .max(radius.top_right)
                .max(radius.bottom_left)
                .max(radius.bottom_right)
                .max(self.border.width)
                .min(bounds.width / 2.);
            for (y, color) in
                super::gradient::rows(stops, bounds.height as u32, self.border.width as u32)
            {
                line(
                    bounds.x + inset,
                    bounds.y + y as f32,
                    bounds.width - 2. * inset,
                    1.,
                    color,
                );
            }
        }
        if let Some(Art::Stripes(first, second)) = self.art {
            for row in 0..bounds.height as usize {
                let color = if row % 2 == 0 { first } else { second };
                line(bounds.x, bounds.y + row as f32, bounds.width, 1., color);
            }
        }
        if let Some(sides) = self.sides {
            let corner = self.border.radius;
            let right = bounds.x + bounds.width;
            let bottom = bounds.y + bounds.height;
            let across = |left: f32, right: f32| (bounds.x + left, bounds.width - left - right);
            let down = |top: f32, bottom: f32| (bounds.y + top, bounds.height - top - bottom);
            let (top_x, top_width) = across(corner.top_left, corner.top_right);
            let (bottom_x, bottom_width) = across(corner.bottom_left, corner.bottom_right);
            let (left_y, left_height) = down(corner.top_left, corner.bottom_left);
            let (right_y, right_height) = down(corner.top_right, corner.bottom_right);
            let lines = [
                (top_x, bounds.y, top_width, 1.),
                (right - 1., right_y, 1., right_height),
                (bottom_x, bottom - 1., bottom_width, 1.),
                (bounds.x, left_y, 1., left_height),
            ];
            for ((x, y, width, height), color) in lines.into_iter().zip(sides) {
                let covered = self.border.width > 0. && color == self.border.color;
                if color.a > 0. && !covered && width > 0. && height > 0. {
                    line(x, y, width, height, color);
                }
            }
        }
        if let Some(Art::Icon(icon, side, color)) = self.art {
            let size = Size::new(side, side);
            let corner = bounds.center() - iced::Vector::new(side / 2., side / 2.);
            let bounds = Rectangle::new(corner, size);
            let picture = Svg::new(Handle::from_memory(icon)).color(color);
            renderer.draw_svg(picture, bounds, bounds);
        }
    }
}

/// 软件渲染只支持线性渐变，径向渐变交给 SVG。
fn glow_picture(glow: &Glow, border: Border, size: Size) -> Handle {
    use std::fmt::Write;

    let Size { width, height } = size;
    let hex = |color: Color| {
        let [r, g, b, _] = color.into_rgba8();
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    let mut stops = String::new();
    for &(at, value) in glow.stops {
        let color = hex(skin::color(value));
        let _ = write!(stops, "<stop offset='{at}' stop-color='{color}'/>");
    }
    let (focus_x, focus_y) = glow.focus;
    let corner = (width.min(height) / 2.).min(border.radius.top_left) - 0.5;
    Handle::from_memory(
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {width} {height}'><defs>\
             <radialGradient id='g' gradientUnits='userSpaceOnUse' cx='{}' cy='{}' r='{}' \
             fx='{}' fy='{}'>{stops}</radialGradient></defs><rect x='.5' y='.5' width='{}' \
             height='{}' rx='{corner}' fill='url(#g)' stroke='{}'/></svg>",
            width / 2.,
            height * glow.center,
            width * glow.radius,
            width * focus_x,
            height * focus_y,
            width - 1.,
            height - 1.,
            hex(border.color),
        )
        .into_bytes(),
    )
}

/// 窗口标题栏上的按钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Close,
    Minimize,
    Maximize,
    Tool,
}

/// 按钮种类，每一种对应 Qt 样式表里的一组规则。
/// 主菜单抽屉里不属于控件的颜色。
pub(crate) struct Drawer {
    pub fill: Color,
    pub edge: Color,
    pub divider: Color,
    pub name: Color,
    pub username: Color,
    /// 账号一栏底部的高度和颜色。
    pub line: Option<(f32, Color)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// 弹窗里的普通按钮。
    Plain,
    /// 普通按钮，文字为危险色。
    PlainDanger,
    /// 强调按钮，`primary="true"`。
    Primary,
    /// 确认删除等危险操作。
    Danger,
    /// 列表弹窗底部的文字按钮，`dialogFooterButton`。
    Footer,
    /// 无边框的链接色按钮。
    Link,
    /// 无边框，悬停时出现浅红底色，用于退出登录。
    Logout,
    /// 侧栏顶部的图标按钮，`navigationTool`。
    Navigation,
    /// 弹窗标题栏的关闭按钮。
    Close,
    /// 弹窗标题栏的返回按钮。
    Back,
    /// 输入栏和聊天标题栏的图标按钮，背景为圆形。
    Compose,
    /// 直角整行按钮，用于抽屉和设置项。
    Row,
    /// 弹窗里的整行按钮，`profileEntry`。
    Entry,
    /// 抽屉顶部的账号。
    Account,
    /// 整行按钮的选中状态。
    RowSelected,
    /// 圆角列表项。
    Item,
    ItemSelected,
    /// 资料页的一排操作，`profileAction`。
    Action,
    ActionDanger,
    /// 消息列表右下角的跳转按钮，`historyDownButton`。
    Jump,
}

impl Look {
    fn button(self, skin: &Skin) -> Option<&Button> {
        match self {
            Self::Plain
            | Self::PlainDanger
            | Self::Footer
            | Self::Action
            | Self::ActionDanger
            | Self::Jump => Some(&skin.button),
            Self::Primary => Some(&skin.primary),
            Self::Danger => Some(&skin.danger),
            _ => None,
        }
    }
}

fn plate(button: &Button, status: Status) -> skin::Plate {
    match status {
        Status::Idle => button.idle,
        Status::Hovered => button.hovered,
        Status::Pressed => button.pressed,
        Status::Disabled => button.disabled,
    }
}

impl Kit {
    /// Qt 给没有专用禁用图的 QIcon 按原图灰度和窗口底色重新着色。
    /// 起点是各套配色下用 generatedIconPixmap 测得的纯黑图标色阶。
    pub(crate) fn icon_ink(self, ink: Rgb, enabled: bool) -> Rgb {
        use chat_theme::Preference;
        if enabled {
            return ink;
        }
        let base = match self.mode {
            Preference::Dark => 140,
            Preference::Platinum => 54,
            _ => 53,
        };
        let [r, g, b] = ink.channels().map(u32::from);
        let gray = (r * 11 + g * 16 + b * 5) / 32;
        let level = base + gray / 3;
        let [r, g, b] = self.colors().canvas.channels().map(|component| {
            let value = u32::from(component);
            if level <= 128 {
                value * level / 128
            } else {
                (value + (level - 128) * 2).min(255)
            }
        });
        Rgb((r << 16) | (g << 8) | b)
    }

    /// 列表行：当前行只用选中底色表示，不画焦点框。
    pub(crate) fn list_row(self, selected: bool) -> impl Fn(Status, bool) -> Face {
        move |status, focused| {
            let look = if selected || focused {
                Look::RowSelected
            } else {
                Look::Row
            };
            self.row_face(look, status, false)
        }
    }

    /// 在线圆点的描边取自行的文字颜色，这里把它设为行的底色。
    pub(super) fn row_face(self, look: Look, status: Status, focused: bool) -> Face {
        let mut face = self.face(look, status, focused);
        face.text = Some(match face.background {
            Some(iced::Background::Color(fill)) => fill,
            _ => rgb(self.colors().panel),
        });
        face
    }

    /// 分区标题的颜色，`plain` 用于没有外观表的主题。
    pub(crate) fn heading_ink(self, plain: Rgb) -> Color {
        self.classic()
            .map_or(rgb(plain), |skin| skin::color(skin.heading))
    }

    pub(crate) fn sidebar_divider(self) -> Color {
        let colors = self.colors();
        rgb(if self.classic().is_some() {
            colors.border
        } else {
            colors.canvas_hover
        })
    }

    /// 经典主题用凹槽分隔内容，返回上边线的颜色，下边线是白色。
    pub(crate) fn groove(self) -> Option<Color> {
        self.classic().map(|skin| skin::color(skin.groove))
    }

    /// 当前主题的外观表，只有经典主题才有。
    pub(super) fn classic(self) -> Option<&'static Skin> {
        skin::skin(self.mode)
    }

    pub(super) fn semibold_look(self, look: Look) -> bool {
        match (look, self.classic()) {
            (Look::Primary, Some(skin)) => skin.primary_bold,
            // Qt 在红色按钮上画的白字比 iced 粗。
            (Look::Primary | Look::Footer | Look::Danger, None) => true,
            _ => false,
        }
    }

    pub(super) fn button_border(self, look: Look) -> f32 {
        match self.classic().and_then(|skin| look.button(skin)) {
            Some(button) => button.idle.face(0.).border.width,
            // Qt 的文字按钮没有边框，高度只有文字区。
            None if look == Look::Link => 0.,
            None => 1.,
        }
    }

    pub(super) fn button_padding(self, look: Look) -> f32 {
        match (self.classic(), look) {
            (Some(skin), Look::Footer) => skin.footer_padding,
            (Some(skin), _) => skin.button_padding,
            (None, Look::Footer) => 14.,
            (None, _) => 12.,
        }
    }

    /// 底部按钮文字区的最小宽度。
    pub(super) fn button_width(self, look: Look) -> f32 {
        match self.classic() {
            Some(skin) if look == Look::Footer => skin.footer_width,
            _ => 0.,
        }
    }

    fn classic_face(self, look: Look, status: Status, focused: bool) -> Option<Face> {
        let skin = self.classic()?;
        let c = self.colors();
        if let Some(button) = look.button(skin) {
            let mut face = plate(button, status).face(skin.button_radius);
            if matches!(look, Look::PlainDanger | Look::ActionDanger) && status != Status::Disabled
            {
                face.text = Some(rgb(c.danger));
            }
            return Some(match (focused, look) {
                (false, _) => face,
                (true, Look::Danger) => face.outlined(rgb(c.danger_soft)),
                (true, _) => face.outlined(rgb(c.focus)),
            });
        }
        match look {
            Look::Close | Look::Back => {
                let button = if look == Look::Close {
                    &skin.caps.close
                } else {
                    &skin.caps.other
                };
                let plate = if self.faded {
                    skin.caps.faded
                } else {
                    plate(button, status)
                };
                let margin = skin.caps.dialog_margin;
                let face = plate.face(skin.caps.radius).inset(margin, margin);
                Some(if focused {
                    face.outlined(skin.caps.focus.map_or(rgb(c.focus), skin::color))
                } else {
                    face
                })
            }
            Look::Account => {
                let drawer = &skin.drawer;
                let fill = match status {
                    Status::Hovered | Status::Pressed => drawer.account_hovered,
                    _ => drawer.account,
                };
                let face = Face {
                    background: fill.background(),
                    ..Face::default()
                };
                Some(if focused {
                    Face {
                        border: border::width(1).color(rgb(c.focus)),
                        ..face
                    }
                } else {
                    face
                })
            }
            Look::Entry if status == Status::Disabled => Some(skin.button.disabled.face(0.)),
            _ => None,
        }
    }

    /// 窗口标题栏按钮的外观。
    pub(crate) fn cap_face(self, cap: Cap, status: Status) -> Face {
        let c = self.colors();
        if let Some(skin) = self.classic() {
            let caps = &skin.caps;
            let button = match cap {
                Cap::Close => &caps.close,
                Cap::Minimize => &caps.minimize,
                Cap::Maximize => &caps.maximize,
                Cap::Tool => &caps.other,
            };
            let (x, y) = caps.margin;
            return plate(button, status).face(caps.radius).inset(x, y);
        }
        let hovered = matches!(status, Status::Hovered | Status::Pressed);
        Face {
            background: hovered.then(|| {
                if cap == Cap::Close {
                    rgb(c.danger_soft).into()
                } else {
                    rgb(c.text).scale_alpha(0.08).into()
                }
            }),
            ..Face::default()
        }
    }

    /// 窗口标题栏的底色。没有渐变的主题在登录页上不画标题栏。
    pub(crate) fn window_bar_face(self, login: bool) -> Face {
        match self.classic() {
            Some(skin) => skin.bar.face(0.),
            None if login => Face::default(),
            None => self.header_face(self.colors().chat_title_bar),
        }
    }

    /// 窗口标题栏上的标题。
    pub(crate) fn window_title(self, title: &'static str) -> super::Ui<'static> {
        let skin = self.classic();
        let mut label = if skin.is_none_or(|skin| skin.bar_bold) {
            self.semibold(title, super::Size::Title)
        } else {
            self.text(title, super::Size::Title)
        };
        if let Some(skin) = skin {
            label = label.color(skin::color(skin.bar.ink));
        }
        let mut label = container(label);
        if self.metrics().title_bar.center_title {
            label = label.padding([0, 8]);
        }
        match skin.and_then(|skin| skin.bar.label) {
            Some(shade) => label
                .style(move |_| container::background(skin::color(shade)))
                .into(),
            None => label.into(),
        }
    }

    pub(crate) fn drawer_look(self) -> Drawer {
        let c = self.colors();
        let Some(skin) = self.classic() else {
            return Drawer {
                fill: rgb(c.surface),
                edge: rgb(c.border),
                divider: rgb(c.border),
                name: rgb(c.text),
                username: rgb(c.text_secondary),
                line: None,
            };
        };
        let drawer = &skin.drawer;
        Drawer {
            fill: skin::color(drawer.fill),
            edge: skin::color(drawer.edge),
            divider: drawer.divider.map_or(rgb(c.border), skin::color),
            name: skin::color(drawer.name),
            username: skin::color(drawer.username),
            line: Some((f32::from(drawer.line.0), skin::color(drawer.line.1))),
        }
    }

    /// 侧栏和聊天顶部的横条，`plain` 是没有渐变的主题使用的底色。
    pub(crate) fn header_face(self, plain: Rgb) -> Face {
        let strip = self.classic().map(|skin| skin.header);
        let (background, line) = match strip {
            Some(strip) => (strip.fill.background(), skin::color(strip.line)),
            None => (Some(rgb(plain).into()), rgb(self.colors().border)),
        };
        Face {
            background,
            ..Face::default()
        }
        .edged([
            Color::TRANSPARENT,
            Color::TRANSPARENT,
            line,
            Color::TRANSPARENT,
        ])
    }

    pub(crate) fn face(self, look: Look, status: Status, focused: bool) -> Face {
        // historyDownButton 的禁用态只变更图标，保留按钮底色、边框和数字。
        let status = match (look, status) {
            (Look::Jump, Status::Disabled) => Status::Idle,
            _ => status,
        };
        if let Some(face) = self.classic_face(look, status, focused) {
            return face;
        }
        let c = self.colors();
        let radius = &self.metrics().radius;
        let color = |value| Some(rgb(value));
        let outline = |width: f32, value: Color, radius: u8| {
            border::rounded(radius).width(width).color(value)
        };
        let clear = Color::TRANSPARENT;
        let entry_edge = match self.classic().and_then(|skin| skin.entry_hover) {
            Some(edge) if matches!(status, Status::Hovered | Status::Pressed) => skin::color(edge),
            _ => clear,
        };
        // 悬停、按下时的底色；第三项是平时的底色。
        let tint = |hovered, pressed, idle: Option<chat_theme::Rgb>| {
            match status {
                Status::Hovered => Some(hovered),
                Status::Pressed => Some(pressed),
                _ => idle,
            }
            .map(|value| rgb(value).into())
        };
        let ring = |idle: Color| if focused { rgb(c.focus) } else { idle };
        let disabled = status == Status::Disabled;
        let ink = |value| color(if disabled { c.text_muted } else { value });
        match look {
            Look::Plain | Look::PlainDanger => Face {
                background: tint(c.canvas_hover, c.selected, Some(c.surface)),
                text: ink(if look == Look::Plain {
                    c.text
                } else {
                    c.danger
                }),
                border: outline(
                    1.,
                    ring(rgb(if disabled { c.border } else { c.input_border })),
                    radius.medium,
                ),
                ..Face::default()
            },
            Look::Primary => Face {
                background: Some(
                    rgb(match status {
                        Status::Idle => c.accent,
                        Status::Hovered => c.accent_hover,
                        Status::Pressed => c.accent_pressed,
                        Status::Disabled => c.accent_disabled,
                    })
                    .into(),
                ),
                text: ink(c.on_accent),
                border: outline(
                    1.,
                    if focused { rgb(c.on_accent) } else { clear },
                    radius.medium,
                ),
                ..Face::default()
            },
            Look::Danger if status == Status::Disabled => Face {
                border: outline(2., rgb(c.border), radius.medium),
                ..self.face(Look::Plain, status, focused)
            },
            Look::Danger => Face {
                background: tint(c.danger_hover, c.danger_hover, Some(c.danger)),
                text: color(c.on_accent),
                border: outline(
                    2.,
                    if focused { rgb(c.danger_soft) } else { clear },
                    radius.medium,
                ),
                ..Face::default()
            },
            Look::Footer => Face {
                background: tint(c.canvas_hover, c.selected, None),
                text: ink(c.accent),
                border: outline(1., ring(clear), radius.medium),
                ..Face::default()
            },
            Look::Link => Face {
                background: tint(c.canvas_hover, c.selected, None),
                text: ink(c.link),
                border: outline(1., ring(clear), radius.medium),
                ..Face::default()
            },
            Look::Logout => Face {
                background: tint(c.danger_soft, c.danger_soft, None),
                text: ink(c.danger),
                border: outline(
                    1.,
                    if focused { rgb(c.danger) } else { entry_edge },
                    if self.classic().is_some() {
                        0
                    } else {
                        radius.medium
                    },
                ),
                ..Face::default()
            },
            Look::Navigation => Face {
                background: tint(c.subtle, c.selected, None),
                text: ink(c.text_secondary),
                border: outline(1., ring(clear), radius.medium),
                ..Face::default()
            },
            Look::Close | Look::Back => Face {
                background: tint(c.canvas_hover, c.selected, None),
                text: ink(c.text),
                border: outline(1., ring(clear), radius.medium),
                ..Face::default()
            },
            Look::Compose => Face {
                background: tint(c.canvas_hover, c.selected, None),
                text: ink(c.text),
                border: outline(1., ring(clear), radius.round_button),
                ..Face::default()
            },
            Look::Row
            | Look::RowSelected
            | Look::Entry
            | Look::Account
            | Look::Item
            | Look::ItemSelected => {
                let selected = matches!(look, Look::RowSelected | Look::ItemSelected);
                let square = !matches!(look, Look::Item | Look::ItemSelected);
                Face {
                    background: if selected {
                        Some(rgb(c.selected).into())
                    } else {
                        tint(c.canvas_hover, c.selected, None)
                    },
                    text: ink(c.text),
                    border: outline(
                        1.,
                        ring(if look == Look::Entry {
                            entry_edge
                        } else {
                            clear
                        }),
                        if square { 0 } else { radius.medium },
                    ),
                    ..Face::default()
                }
            }
            Look::Jump => Face {
                background: tint(c.canvas_hover, c.canvas_hover, Some(c.surface)),
                text: ink(c.text),
                border: outline(1., ring(rgb(c.input_border)), radius.pill),
                ..Face::default()
            },
            Look::Action | Look::ActionDanger => Face {
                background: tint(c.canvas_hover, c.selected, Some(c.subtle)),
                text: ink(if look == Look::Action {
                    c.text
                } else {
                    c.danger
                }),
                border: outline(1., ring(rgb(c.border)), radius.medium),
                ..Face::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chat_theme::Preference::*;

    #[test]
    fn offline_icons_and_jump_button_match_qt() {
        // Qt 6.12 generatedIconPixmap(Disabled) 对三种原色的输出。
        for (mode, toolbar, secondary, arrow) in [
            (Xp, 0x9499a0, 0x8a8e95, 0x5d6065),
            (Platinum, 0x7f7f7f, 0x7f7f7f, 0x616161),
            (Aqua, 0x8d8d8d, 0x8d8d8d, 0x606060),
            (Dark, 0xc8d0db, 0x9ea6b1, 0xc8d0db),
            (Light, 0x6d6f71, 0x989c9e, 0x6d6f71),
        ] {
            let kit = Kit {
                skin: mode.theme(false),
                mode,
                still: true,
                faded: false,
            };
            let c = kit.colors();
            for (ink, expected) in [
                (c.toolbar_icon, toolbar),
                (c.text_secondary, secondary),
                (c.text, arrow),
            ] {
                assert_eq!(kit.icon_ink(ink, false), Rgb(expected), "{mode:?}");
                assert_eq!(kit.icon_ink(ink, true), ink);
            }
            let idle = kit.face(Look::Jump, Status::Idle, false);
            let disabled = kit.face(Look::Jump, Status::Disabled, false);
            assert_eq!(disabled.background, idle.background);
            assert_eq!(disabled.border, idle.border);
            assert_eq!(disabled.text, idle.text);
        }
    }
}
