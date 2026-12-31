use super::{
    Face, Input, Kit, Look, Size, Ui, icon, press,
    rim::Rim,
    skin::{Plate, color},
};
use crate::{Action, appearance::rgb, view::margins};
use iced::{
    Center, Color, Fill, Length, Padding, Pixels, Point, Rectangle, Renderer, Theme, border, mouse,
    widget::{
        TextInput, canvas, column, container, row, space, stack, text::LineHeight, text_input,
        tooltip,
    },
};

impl Kit {
    /// 输入框四边在平时和悬停时的颜色，依次为上、右、下、左。
    fn field_sides(self, search: bool) -> [[Color; 4]; 2] {
        let c = self.colors();
        let hovered = [rgb(c.input_hover); 4];
        match self.classic() {
            Some(skin) if search => [
                skin.search.map(color),
                skin.search_hover.map_or(hovered, |sides| sides.map(color)),
            ],
            Some(skin) => [skin.field.map(color), hovered],
            None => [
                [rgb(if search { c.border } else { c.input_border }); 4],
                hovered,
            ],
        }
    }

    fn field_radius(self, search: bool) -> f32 {
        match self.classic() {
            Some(skin) if search => skin.search_radius,
            Some(_) => 0.,
            None if search => self.metrics().radius.large.into(),
            None => self.metrics().radius.medium.into(),
        }
    }

    fn field_style(
        self,
        search: bool,
    ) -> impl Fn(&Theme, text_input::Status) -> text_input::Style + 'static {
        let c = self.colors();
        let [idle, hovered] = self.field_sides(search);
        let radius = self.field_radius(search);
        let skin = self.classic();
        let focus = match skin {
            Some(skin) if search => skin.search_focus.map_or(rgb(c.focus), color),
            None if search => rgb(c.focus).scale_alpha(0.65),
            _ => rgb(c.focus),
        };
        let selection = self.selection();
        move |_, status| text_input::Style {
            background: rgb(c.surface).into(),
            border: border::rounded(radius).width(1).color(match status {
                text_input::Status::Focused { .. } => focus,
                text_input::Status::Hovered => hovered[0],
                _ => idle[0],
            }),
            icon: rgb(c.text_muted),
            placeholder: rgb(c.text_muted),
            value: rgb(if matches!(status, text_input::Status::Disabled) {
                c.text_muted
            } else {
                c.text
            }),
            selection,
        }
    }

    /// 多行输入框的外框。
    pub(crate) fn area_face(self, hovered: bool, focused: bool) -> Face {
        let [idle, hot] = self.field_sides(false);
        self.framed(
            self.field_radius(false),
            if hovered { hot } else { idle },
            focused,
        )
    }

    /// 消息输入框的外框，只有经典主题才画。
    pub(crate) fn compose_face(self, hovered: bool, focused: bool) -> Face {
        let Some(skin) = self.classic() else {
            return Face::default();
        };
        let sides = if hovered {
            [rgb(self.colors().input_hover); 4]
        } else {
            skin.compose.map(color)
        };
        self.framed(skin.search_radius, sides, focused)
    }

    fn framed(self, radius: f32, sides: [Color; 4], focused: bool) -> Face {
        let c = self.colors();
        let face = Face {
            background: Some(rgb(c.surface).into()),
            border: border::rounded(radius).width(1).color(sides[0]),
            ..Face::default()
        }
        .edged(sides);
        if focused {
            face.outlined(rgb(c.focus))
        } else {
            face
        }
    }

    /// 选中文字的底色。
    pub(super) fn selection(self) -> Color {
        self.classic()
            .map_or(rgb(self.colors().accent).scale_alpha(0.35), |skin| {
                skin.selection
            })
    }

    fn rim<'a>(self, input: TextInput<'a, Action>, search: bool) -> Rim<'a> {
        let [idle, hovered] = self.field_sides(search);
        Rim {
            input: input.style(self.field_style(search)),
            radius: self.field_radius(search),
            idle,
            hovered,
        }
    }

    fn sized_field<'a>(
        self,
        placeholder: &str,
        value: &str,
        size: Size,
        height: f32,
    ) -> TextInput<'a, Action> {
        let line = self.line(size);
        text_input(placeholder, value)
            .font(self.regular_font())
            .size(self.px(size))
            .line_height(LineHeight::Absolute(Pixels(line)))
            .padding([
                ((height - line) / 2.).max(0.),
                if self.classic().is_some() { 7. } else { 15. },
            ])
    }

    /// 单行输入框，高度与 Qt 的 QLineEdit 相同。
    pub(crate) fn input<'a>(self, placeholder: &str, value: &str) -> Input<'a> {
        self.input_sized(placeholder, value, Size::Body)
    }
    /// 字号不同的单行输入框，高度不变。
    pub(crate) fn input_sized<'a>(self, placeholder: &str, value: &str, size: Size) -> Input<'a> {
        let height = f32::from(self.metrics().control.input) + 2.;
        Input(self.rim(self.sized_field(placeholder, value, size, height), false))
    }

    /// 只读的单行内容，可以选择和复制。
    pub(crate) fn read_only<'a>(self, placeholder: &str, value: &str) -> Input<'a> {
        self.input(placeholder, value).on_input(|_| Action::Ignore)
    }

    /// 带放大镜的搜索框。`make` 用来补充 id 和回调。
    pub(crate) fn search<'a>(
        self,
        placeholder: &str,
        value: &str,
        make: impl FnOnce(TextInput<'a, Action>) -> TextInput<'a, Action>,
    ) -> Ui<'a> {
        let height = f32::from(self.metrics().control.input) + 2.;
        let field = make(self.sized_field(placeholder, value, Size::Meta, height));
        let padding = Padding::from([((height - self.line(Size::Meta)) / 2.).max(0.), 12.]);
        let (side, left) = self
            .classic()
            .map_or((16, 7.), |skin| (18, skin.search_padding));
        let glyph = self.glyph(icon!("search"), side, rgb(self.colors().text_muted));
        stack![
            Ui::from(self.rim(
                field.padding(padding.left(left + f32::from(side) + 11.)),
                true
            )),
            container(glyph)
                .center_y(Fill)
                .padding(Padding::ZERO.left(left))
        ]
        .height(height)
        .into()
    }

    pub(crate) fn tooltip<'a>(
        self,
        content: impl Into<Ui<'a>>,
        hint: impl Into<std::borrow::Cow<'a, str>>,
    ) -> Ui<'a> {
        let hint = hint.into();
        if hint.is_empty() {
            return content.into();
        }
        let c = self.colors();
        let radius = self.metrics().radius.medium;
        let (face, padding) = match self.classic() {
            Some(skin) => (skin.tooltip.face(0.), [9.5, 12.]),
            None => (
                Face {
                    background: Some(rgb(c.panel).into()),
                    border: border::rounded(radius).width(1).color(rgb(c.border)),
                    ..Face::default()
                },
                [6., 10.],
            ),
        };
        tooltip(
            content,
            container(self.text(hint, Size::Body))
                .padding(padding)
                .style(move |_| face.container()),
            tooltip::Position::FollowCursor,
        )
        .padding(0)
        .delay(std::time::Duration::from_millis(700))
        .into()
    }

    pub(crate) fn divider<'a>(self) -> Ui<'a> {
        let color = rgb(self.colors().border);
        container(space::horizontal().height(1))
            .width(Fill)
            .style(move |_| container::background(color))
            .into()
    }

    /// 开关；经典主题显示为勾选框。没有 `action` 时为禁用状态。
    pub(crate) fn toggle<'a>(self, on: bool, action: Option<Action>) -> Ui<'a> {
        let sizes = &self.metrics().dialog;
        let enabled = action.is_some();
        press(
            canvas(Toggle {
                kit: self,
                on,
                enabled,
            })
            .width(f32::from(sizes.toggle_width))
            .height(f32::from(sizes.toggle_height)),
        )
        .on_press_maybe(action)
        .paint(move |_, focused| super::Face {
            border: border::rounded(f32::from(sizes.toggle_height) / 2.)
                .width(if focused { 1.5 } else { 0. })
                .color(rgb(self.colors().focus)),
            ..super::Face::default()
        })
        .into()
    }

    /// 设置项：彩色图标、标题、说明和开关，点按整行即可切换。
    pub(crate) fn setting_row<'a>(
        self,
        icon: super::Glyph,
        tile: chat_theme::Rgb,
        title: &'a str,
        about: &'a str,
        on: bool,
        action: Option<Action>,
    ) -> Ui<'a> {
        let sizes = &self.metrics().setting;
        let radius = self.metrics().radius.setting_tile;
        let glyph = self.glyph(icon, sizes.glyph, rgb(self.colors().tile_glyph));
        let badge = container(glyph)
            .center(f32::from(sizes.tile))
            .style(move |_| container::background(rgb(tile)).border(border::rounded(radius)));
        let labels = column![
            self.text(title, Size::Title),
            self.secondary(about, Size::Meta)
        ]
        .spacing(f32::from(sizes.text_spacing))
        .width(Fill);
        press(
            row![
                container(badge).align_top(Length::Shrink),
                labels,
                self.toggle(on, action.clone())
            ]
            .spacing(f32::from(sizes.row_spacing))
            .align_y(Center),
        )
        .width(Fill)
        .padding(margins(sizes.row_margins))
        .skip_focus()
        .on_press_maybe(action)
        .look(self, Look::Row)
        .into()
    }

    pub(crate) fn checkbox<'a>(self, label: &'a str, on: bool, action: Option<Action>) -> Ui<'a> {
        self.choice(label, on, action, false)
    }

    pub(crate) fn radio<'a>(self, label: &'a str, on: bool, action: Option<Action>) -> Ui<'a> {
        self.choice(label, on, action, true)
    }

    fn choice<'a>(self, label: &'a str, on: bool, action: Option<Action>, round: bool) -> Ui<'a> {
        let c = self.colors();
        let side = self.mark_side();
        press(self.text(label, Size::Body))
            .on_press_maybe(action)
            .padding(Padding::ZERO.left(side + 8.))
            .indicator(side, move |status, focused| {
                self.mark_face(on, round, status, focused)
            })
            .paint(move |status, _| Face {
                text: Some(rgb(if status == super::Status::Disabled {
                    c.text_muted
                } else {
                    c.text
                })),
                ..Face::default()
            })
            .into()
    }

    /// 勾选框和单选框图形的边长。
    pub(crate) fn mark_side(self) -> f32 {
        self.classic().map_or(18., |skin| skin.mark.side)
    }

    pub(crate) fn mark_face(
        self,
        on: bool,
        round: bool,
        status: super::Status,
        focused: bool,
    ) -> Face {
        let c = self.colors();
        let radius = &self.metrics().radius;
        let disabled = status == super::Status::Disabled;
        let face = if let Some(skin) = self.classic() {
            let mark = &skin.mark;
            let plate: &Plate = match (on, round, status) {
                (true, true, _) => &mark.chosen,
                (true, false, _) => &mark.checked,
                (_, _, super::Status::Hovered | super::Status::Pressed) => &mark.hovered,
                _ => &mark.idle,
            };
            plate.face(if round { 7. } else { mark.radius })
        } else {
            let (width, fill, edge) = match (on, round) {
                (true, true) => (5., c.on_accent, c.accent),
                (true, false) => (1., c.accent, c.accent),
                _ if disabled => (1., c.surface, c.border),
                _ => (1., c.surface, c.border_strong),
            };
            Face {
                background: Some(rgb(fill).into()),
                border: border::rounded(if round { radius.radio } else { radius.small })
                    .width(width)
                    .color(rgb(edge)),
                ..Face::default()
            }
        };
        let face = if focused {
            face.outlined(rgb(c.focus))
        } else {
            face
        };
        if on && !round {
            face.icon(icon!("check"), self.mark_side() - 2., rgb(c.check_mark))
        } else {
            face
        }
    }
}

struct Toggle {
    kit: Kit,
    on: bool,
    enabled: bool,
}

impl canvas::Program<Action> for Toggle {
    type State = ();

    fn draw(
        &self,
        (): &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let c = self.kit.colors();
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        if self.kit.metrics().dialog.toggle_checkbox {
            self.draw_checkbox(&mut frame, cursor.is_over(bounds));
            return vec![frame.into_geometry()];
        }
        let mut track = if self.on {
            rgb(c.accent)
        } else {
            rgb(c.border_strong).scale_alpha(0.45)
        };
        if !self.enabled {
            track = track.scale_alpha(0.5);
        }
        let size = bounds.size();
        frame.fill(
            &canvas::Path::rounded_rectangle(Point::ORIGIN, size, (size.height / 2.).into()),
            track,
        );
        let radius = (size.height - 6.) / 2.;
        let x = if self.on {
            size.width - radius - 3.
        } else {
            radius + 3.
        };
        frame.fill(
            &canvas::Path::circle(Point::new(x, radius + 3.), radius),
            rgb(c.surface),
        );
        vec![frame.into_geometry()]
    }
}

impl Toggle {
    fn draw_checkbox(&self, frame: &mut canvas::Frame, hovered: bool) {
        let c = self.kit.colors();
        let side = f32::from(self.kit.metrics().dialog.checkbox);
        let size = frame.size();
        let origin = Point::new(
            size.width - side - 0.5,
            ((size.height - side) / 2.).floor() + 0.5,
        );
        let (edge, face) = match (self.enabled, hovered) {
            (false, _) => (c.border, c.subtle),
            (true, true) => (c.focus, c.surface),
            (true, false) => (c.input_border, c.surface),
        };
        let face = rgb(face);
        let shade = Color {
            r: face.r / 1.12,
            g: face.g / 1.12,
            b: face.b / 1.12,
            a: 1.,
        };
        let end = Point::new(origin.x + side, origin.y + side);
        let square = canvas::Path::rectangle(origin, iced::Size::new(side, side));
        frame.fill(
            &square,
            canvas::gradient::Linear::new(origin, end)
                .add_stop(0., shade)
                .add_stop(1., face),
        );
        frame.stroke(&square, canvas::Stroke::default().with_color(rgb(edge)));
        if self.on {
            let at = |x: f32, y: f32| Point::new(origin.x + side * x, origin.y + side * y);
            let tick = canvas::Path::new(|path| {
                path.move_to(at(0.25, 0.5));
                path.line_to(at(0.43, 0.7));
                path.line_to(at(0.77, 0.3));
            });
            frame.stroke(
                &tick,
                canvas::Stroke::default()
                    .with_color(rgb(if self.enabled {
                        c.check_mark
                    } else {
                        c.text_muted
                    }))
                    .with_width(side / 6.5)
                    .with_line_cap(canvas::LineCap::Round)
                    .with_line_join(canvas::LineJoin::Round),
            );
        }
    }
}
