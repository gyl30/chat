use super::{Kit, Look, Size, Ui, icon, press};
use crate::{Action, appearance::rgb, view::margins};
use iced::{
    Center, Color, Fill, Length, Padding, Pixels, Point, Rectangle, Renderer, Theme, border, mouse,
    widget::{
        TextInput, canvas, column, container, row, scrollable, space, stack, text::LineHeight,
        text_input, tooltip,
    },
};

impl Kit {
    fn field_style(
        self,
        search: bool,
    ) -> impl Fn(&Theme, text_input::Status) -> text_input::Style + 'static {
        let c = self.colors();
        let radius = &self.metrics().radius;
        move |_, status| text_input::Style {
            background: rgb(c.surface).into(),
            border: border::rounded(if search { radius.large } else { radius.medium })
                .width(1)
                .color(match status {
                    text_input::Status::Focused { .. } if search => rgb(c.focus).scale_alpha(0.65),
                    text_input::Status::Focused { .. } => rgb(c.focus),
                    text_input::Status::Hovered => rgb(c.input_hover),
                    _ if search => rgb(c.border),
                    _ => rgb(c.input_border),
                }),
            icon: rgb(c.text_muted),
            placeholder: rgb(c.text_muted),
            value: rgb(if matches!(status, text_input::Status::Disabled) {
                c.text_muted
            } else {
                c.text
            }),
            selection: rgb(c.accent).scale_alpha(0.35),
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
            .padding([((height - line) / 2.).max(0.), 12.])
    }

    /// 单行输入框，高度与 Qt 的 QLineEdit 相同。
    pub(crate) fn input<'a>(self, placeholder: &str, value: &str) -> TextInput<'a, Action> {
        let height = f32::from(self.metrics().control.input) + 2.;
        self.sized_field(placeholder, value, Size::Body, height)
            .style(self.field_style(false))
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
        let glyph = self.glyph(icon!("search"), 18, rgb(self.colors().text_muted));
        stack![
            field
                .padding(padding.left(34))
                .style(self.field_style(true)),
            container(glyph)
                .center_y(Fill)
                .padding(Padding::ZERO.left(6))
        ]
        .height(height)
        .into()
    }

    pub(crate) fn tooltip<'a>(self, content: impl Into<Ui<'a>>, hint: &'a str) -> Ui<'a> {
        if hint.is_empty() {
            return content.into();
        }
        let c = self.colors();
        let radius = self.metrics().radius.medium;
        tooltip(
            content,
            container(self.text(hint, Size::Body))
                .padding([6, 10])
                .style(move |_| {
                    container::background(rgb(c.panel))
                        .border(border::rounded(radius).width(1).color(rgb(c.border)))
                }),
            tooltip::Position::FollowCursor,
        )
        .padding(0)
        .delay(std::time::Duration::from_millis(700))
        .into()
    }

    /// 纵向滚动区，滚动条细窄且不占内容宽度。
    pub(crate) fn scroll<'a>(
        self,
        content: impl Into<Ui<'a>>,
    ) -> scrollable::Scrollable<'a, Action> {
        scrollable(content)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(8)
                    .scroller_width(6)
                    .margin(0),
            ))
            .style(self.scroll_style())
    }

    pub(crate) fn scroll_style(
        self,
    ) -> impl Fn(&Theme, scrollable::Status) -> scrollable::Style + 'static {
        let radius = &self.metrics().radius;
        move |theme, status| {
            let active = matches!(
                status,
                scrollable::Status::Hovered {
                    is_vertical_scrollbar_hovered: true,
                    ..
                } | scrollable::Status::Dragged {
                    is_vertical_scrollbar_dragged: true,
                    ..
                }
            );
            let rail = scrollable::Rail {
                background: None,
                border: border::rounded(0),
                scroller: scrollable::Scroller {
                    background: Color::from_rgba8(
                        128,
                        128,
                        128,
                        if active { 170. / 255. } else { 110. / 255. },
                    )
                    .into(),
                    border: border::rounded(if active {
                        radius.small
                    } else {
                        radius.scroll_handle
                    }),
                },
            };
            scrollable::Style {
                container: container::Style::default(),
                vertical_rail: rail,
                horizontal_rail: rail,
                gap: None,
                ..scrollable::default(theme, status)
            }
        }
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
        let radius = &self.metrics().radius;
        let enabled = action.is_some();
        let (border_width, fill, edge) = match (on, round) {
            (true, true) => (5., c.on_accent, c.accent),
            (true, false) => (1., c.accent, c.accent),
            _ if enabled => (1., c.surface, c.border_strong),
            _ => (1., c.surface, c.border),
        };
        let corner = if round { radius.radio } else { radius.small };
        let mark: Ui<'_> = if on && !round {
            self.glyph(icon!("check"), 16, rgb(c.check_mark)).into()
        } else {
            space::horizontal().width(16).height(16).into()
        };
        let indicator = container(mark).padding(1).style(move |_| {
            container::background(rgb(fill))
                .border(border::rounded(corner).width(border_width).color(rgb(edge)))
        });
        press(
            row![indicator, self.text(label, Size::Body)]
                .spacing(8)
                .align_y(Center),
        )
        .on_press_maybe(action)
        .paint(move |status, focused| super::Face {
            text: Some(rgb(if status == super::Status::Disabled {
                c.text_muted
            } else {
                c.text
            })),
            border: border::rounded(radius.small)
                .width(if focused { 1. } else { 0. })
                .color(rgb(c.focus)),
            ..super::Face::default()
        })
        .into()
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
