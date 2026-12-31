use super::{
    Entry, Face, Glyph, Kit, Look, Popup, Press, Size, Status, Ui, icon, press,
    skin::{Combo, color},
};
use crate::{Action, appearance::rgb};
use chat_theme::Rgb;
use iced::{
    Background, Center, Color, Element, Fill, Length, Padding, Rectangle,
    advanced::{
        Layout, Renderer as _, Widget,
        layout::{Limits, Node},
        mouse, renderer,
        widget::Tree,
    },
    border,
    widget::{column, container, row, space, stack},
};
use std::borrow::Cow;

/// 资料和设置弹窗里的整行条目。
pub struct Line<'a> {
    pub icon: Glyph,
    pub label: Cow<'a, str>,
    /// 右侧的数量或状态。
    pub detail: String,
    pub chevron: bool,
    pub danger: bool,
    pub action: Option<Action>,
}

impl<'a> Line<'a> {
    pub(crate) fn new(icon: Glyph, label: impl Into<Cow<'a, str>>, action: Option<Action>) -> Self {
        Self {
            icon,
            label: label.into(),
            detail: String::new(),
            chevron: true,
            danger: false,
            action,
        }
    }
}

/// 联系人、群聊、成员等列表中的一行。
pub struct Person<'a> {
    pub avatar: Ui<'a>,
    pub avatar_size: u16,
    /// 点按头像时执行，没有时与整行相同。
    pub on_avatar: Option<Action>,
    pub name: String,
    pub about: String,
    pub about_color: Rgb,
    pub online: bool,
    /// 右侧的内容和它的宽度。
    pub trailing: Option<(Ui<'a>, f32)>,
    pub height: u16,
    pub width: f32,
}

const SIDE: f32 = 15.;
const GAP: f32 = 11.;
const TRAILING_GAP: f32 = 12.;
const DOT: f32 = 10.;
const RING: f32 = 2.;
/// 在线圆点超出头像右下角的距离。
const DOT_EDGE: f32 = 2.;

struct Dot {
    color: Color,
    side: f32,
}

/// 在线圆点。描边与所在行的底色相同，行通过 `Face::text` 传入底色。
pub(crate) fn presence_dot<'a>(color: Color, side: f32) -> Ui<'a> {
    Element::new(Dot { color, side })
}

impl Widget<Action, iced::Theme, iced::Renderer> for Dot {
    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(self.side.into(), self.side.into())
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, _: &Limits) -> Node {
        Node::new(iced::Size::new(self.side, self.side))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        let mut disc = |bounds: Rectangle, color| {
            let quad = renderer::Quad {
                bounds,
                border: border::rounded(bounds.width / 2.),
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, color);
        };
        disc(layout.bounds(), style.text_color);
        disc(layout.bounds().shrink(RING), self.color);
    }
}

impl Kit {
    /// 图标在左、文字在 60 像素处的整行条目。
    pub(crate) fn entry<'a>(self, line: Line<'a>) -> Press<'a> {
        let c = self.colors();
        let ink = if line.action.is_none() {
            c.text_muted
        } else if line.danger {
            c.danger
        } else {
            c.text
        };
        let tint = if line.danger || line.action.is_none() {
            ink
        } else {
            c.navigation_icon
        };
        let mut content = row![
            self.glyph(line.icon, 24, rgb(tint)),
            space::horizontal().width(22),
            self.tinted(line.label, Size::Body, ink),
            space::horizontal(),
        ]
        .align_y(Center);
        if !line.detail.is_empty() {
            content = content.push(self.secondary(line.detail, Size::Meta));
        }
        if line.chevron {
            content = content.push(space::horizontal().width(8)).push(self.glyph(
                icon!("chevron-right"),
                16,
                rgb(c.text_muted),
            ));
        }
        press(container(content).center_y(Fill))
            .width(Fill)
            .height(46)
            .padding([0, 14])
            .on_press_maybe(line.action)
            .look(self, Look::Entry)
    }

    /// 图标在上、文字在下的方块按钮。
    pub(crate) fn tile<'a>(
        self,
        icon: Glyph,
        label: &'a str,
        danger: bool,
        action: Option<Action>,
    ) -> Press<'a> {
        let c = self.colors();
        let ink = if action.is_none() {
            c.text_muted
        } else if danger {
            c.danger
        } else {
            c.text
        };
        let content = column![
            self.glyph(
                icon,
                24,
                rgb(if danger || action.is_none() {
                    ink
                } else {
                    c.navigation_icon
                })
            ),
            self.tinted(label, Size::Body, ink)
        ]
        .spacing(2)
        .align_x(Center);
        press(container(content).center(Fill))
            .width(Fill)
            .height(60)
            .on_press_maybe(action)
            .look(
                self,
                if danger {
                    Look::ActionDanger
                } else {
                    Look::Action
                },
            )
    }

    /// 列表行。`width` 是整行宽度，名称和说明按它省略。
    pub(crate) fn person<'a>(self, person: Person<'a>) -> Press<'a> {
        let c = self.colors();
        let size = f32::from(person.avatar_size);
        let avatar: Ui<'a> = match person.on_avatar {
            Some(action) => press(person.avatar).skip_focus().on_press(action).into(),
            None => person.avatar,
        };
        let mut picture =
            stack![container(avatar).padding(Padding::from([DOT_EDGE, 0.]).right(DOT_EDGE))];
        if person.online {
            let dot = presence_dot(rgb(c.online), DOT);
            picture = picture.push(container(dot).align_right(Fill).align_bottom(Fill));
        }
        let room = person.width
            - 2. * SIDE
            - size
            - GAP
            - person
                .trailing
                .as_ref()
                .map_or(0., |(_, width)| width + TRAILING_GAP);
        let name_size = if person.avatar_size > 40 {
            Size::Title
        } else {
            Size::Body
        };
        let name = self.elide(&person.name, name_size, self.semibold_font(), room);
        let mut labels = column![self.semibold(name, name_size).color(rgb(c.text))].width(Fill);
        if !person.about.is_empty() {
            let about = self.elide(&person.about, Size::Meta, self.regular_font(), room);
            labels = labels.push(self.tinted(about, Size::Meta, person.about_color));
        }
        let mut content =
            row![picture, space::horizontal().width(GAP - DOT_EDGE), labels].align_y(Center);
        if let Some((trailing, _)) = person.trailing {
            content = content
                .push(space::horizontal().width(TRAILING_GAP))
                .push(trailing);
        }
        press(container(content).center_y(Fill))
            .width(Fill)
            .height(f32::from(person.height))
            .padding(Padding::from([0., SIDE]))
            .paint(move |status, focused| {
                let mut face = self.face(Look::Row, status, focused);
                face.text = Some(match face.background {
                    Some(Background::Color(fill)) => fill,
                    _ => rgb(c.panel),
                });
                face
            })
    }

    /// 下拉框。`options` 是按显示顺序排列的选项，当前项显示在框内。
    pub(crate) fn combo<'a>(self, options: Vec<(String, Action)>, current: usize) -> Ui<'a> {
        let c = self.colors();
        let label = options
            .get(current)
            .map(|(label, _)| label.clone())
            .unwrap_or_default();
        let chevron = self.glyph(icon!("chevron-down"), 12, rgb(c.text_secondary));
        let (drop, left): (Ui<'a>, f32) = match self.classic() {
            Some(skin) => (self.drop_button(&skin.combo, chevron), skin.combo.padding),
            None => (container(chevron).padding([0, 9]).into(), 11.),
        };
        let content = row![
            space::horizontal().width(left),
            self.text(label, Size::Body),
            space::horizontal(),
            drop
        ]
        .align_y(Center);
        press(container(content).center_y(Fill))
            .width(Fill)
            .height(f32::from(self.metrics().control.input) + 2.)
            .on_press_at(move |spot| {
                let entries = options
                    .iter()
                    .map(|(label, action)| Entry::plain(label.clone(), action.clone()))
                    .collect();
                Popup::combo(spot, entries, current)
            })
            .paint(move |status, focused| self.combo_face(status, focused))
            .into()
    }

    /// 经典主题下拉框右侧单独的箭头按钮。
    fn drop_button<'a>(self, combo: &'static Combo, chevron: impl Into<Ui<'a>>) -> Ui<'a> {
        let clear = Color::TRANSPARENT;
        let button = press(container(chevron).center(Fill))
            .width(combo.drop_width)
            .height(Fill)
            .passive()
            .paint(move |status, _| {
                let plate = if status == Status::Hovered {
                    &combo.drop.hovered
                } else {
                    &combo.drop.idle
                };
                let face = plate.face(border::right((combo.radius - 1.).max(0.)));
                match combo.drop_line {
                    Some(line) => face.edged([clear, clear, clear, color(line)]),
                    None => face,
                }
            });
        container(button)
            .padding(Padding::from([1, 0]).right(1))
            .into()
    }

    fn combo_face(self, status: Status, focused: bool) -> Face {
        let c = self.colors();
        let hovered = status == Status::Hovered;
        if let Some(skin) = self.classic() {
            let face = skin.combo.plate.face(skin.combo.radius);
            return if focused {
                face.outlined(rgb(c.focus))
            } else if hovered {
                face.outlined(rgb(c.input_hover))
            } else {
                face
            };
        }
        Face {
            background: Some(rgb(c.surface).into()),
            border: border::rounded(self.metrics().radius.medium)
                .width(1)
                .color(rgb(if focused {
                    c.focus
                } else if hovered {
                    c.input_hover
                } else {
                    c.input_border
                })),
            ..Face::default()
        }
    }
}
