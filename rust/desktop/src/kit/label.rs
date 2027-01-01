//! 可以用鼠标选择并复制的文字，对应 Qt 中允许用鼠标选择的 QLabel。
use super::{Kit, Size, Ui};
use crate::{Action, appearance::rgb};
use iced::{
    Color, Element, Event, Length, Pixels, Point, Rectangle, Size as Extent, Vector,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget,
        clipboard::Kind,
        graphics::text::{Paragraph, cosmic_text::Cursor},
        layout::{Limits, Node},
        mouse, renderer,
        text::{Paragraph as _, Renderer as _, paragraph::Plain},
        widget::{
            Tree,
            text::{Format, layout as arrange},
            tree::{self, Tag},
        },
    },
    keyboard,
    widget::text::{Alignment, LineHeight},
};
use unicode_segmentation::UnicodeSegmentation;

struct Label {
    value: String,
    format: Format<iced::Font>,
    color: Color,
    fill: Color,
    selected: Color,
}

#[derive(Default)]
struct State {
    text: Plain<Paragraph>,
    selection: Option<(Cursor, Cursor)>,
    dragging: bool,
    focused: bool,
    last_click: Option<mouse::Click>,
}

impl State {
    /// 按先后顺序排列的选中范围，没有选中文字时为空。
    fn range(&self) -> Option<(Cursor, Cursor)> {
        let (from, to) = self.selection?;
        match (from.line, from.index).cmp(&(to.line, to.index)) {
            std::cmp::Ordering::Less => Some((from, to)),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some((to, from)),
        }
    }

    fn origin(&self, bounds: Rectangle) -> Point {
        let text = self.text.raw();
        bounds.anchor(text.min_bounds(), text.align_x(), text.align_y())
    }

    fn cursor_at(&self, bounds: Rectangle, point: Point) -> Option<Cursor> {
        let local = point - self.origin(bounds);
        self.text.raw().buffer().hit(local.x, local.y)
    }
}

/// `at` 所在的单词，三击时为整段。
fn around(line: &str, at: Cursor, kind: mouse::click::Kind) -> (Cursor, Cursor) {
    let span = |from, to| (Cursor::new(at.line, from), Cursor::new(at.line, to));
    match kind {
        mouse::click::Kind::Single => (at, at),
        mouse::click::Kind::Double => line
            .split_word_bound_indices()
            .find(|(start, word)| at.index < start + word.len())
            .or_else(|| line.split_word_bound_indices().next_back())
            .map_or((at, at), |(start, word)| span(start, start + word.len())),
        mouse::click::Kind::Triple => span(0, line.len()),
    }
}

/// 两个位置之间的文字。`lines` 是原文按换行分开的各段。
fn between(value: &str, from: Cursor, to: Cursor) -> String {
    let lines: Vec<&str> = value.split('\n').collect();
    (from.line..=to.line)
        .filter_map(|index| {
            let line = lines.get(index)?;
            let start = if index == from.line { from.index } else { 0 };
            let end = if index == to.line {
                to.index
            } else {
                line.len()
            };
            line.get(start..end)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn everything(value: &str) -> (Cursor, Cursor) {
    let last = value.split('\n').count() - 1;
    let end = value.split('\n').next_back().map_or(0, str::len);
    (Cursor::new(0, 0), Cursor::new(last, end))
}

impl Widget<Action, iced::Theme, iced::Renderer> for Label {
    fn tag(&self) -> Tag {
        Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Extent<Length> {
        Extent::new(self.format.width, self.format.height)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<State>();
        if state.text.content() != self.value {
            state.selection = None;
        }
        arrange(&mut state.text, renderer, limits, &self.value, self.format)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let before = state.selection;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let point = cursor
                    .position_over(bounds)
                    .filter(|_| *button == mouse::Button::Left && !shell.is_event_captured());
                let Some(point) = point else {
                    if !(cursor.is_over(bounds) && *button == mouse::Button::Right) {
                        state.selection = None;
                        state.focused = false;
                    }
                    if state.selection != before {
                        shell.request_redraw();
                    }
                    return;
                };
                let click = mouse::Click::new(point, mouse::Button::Left, state.last_click);
                state.last_click = Some(click);
                state.selection = state.cursor_at(bounds, point).map(|at| {
                    let line = self.value.split('\n').nth(at.line).unwrap_or_default();
                    around(line, at, click.kind())
                });
                state.dragging = click.kind() == mouse::click::Kind::Single;
                state.focused = true;
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                let head = cursor
                    .land()
                    .position()
                    .and_then(|point| state.cursor_at(bounds, point));
                if let (Some((from, _)), Some(head)) = (state.selection, head) {
                    state.selection = Some((from, head));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if state.focused => {
                state.dragging = false;
                if let Some((from, to)) = state.range() {
                    clipboard.write(Kind::Primary, between(&self.value, from, to));
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                ..
            }) if state.focused && modifiers.command() && !shell.is_event_captured() => {
                match key.to_latin(*physical_key) {
                    Some('c') => {
                        if let Some((from, to)) = state.range() {
                            clipboard.write(Kind::Standard, between(&self.value, from, to));
                        }
                        shell.capture_event();
                    }
                    Some('a') => {
                        state.selection = Some(everything(&self.value));
                        shell.capture_event();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        if state.selection != before {
            shell.request_redraw();
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let text = state.text.raw();
        let at = state.origin(layout.bounds());
        renderer.fill_paragraph(text, at, self.color, *viewport);
        let Some((from, to)) = state.range() else {
            return;
        };
        for run in text.buffer().layout_runs() {
            let Some((x, width)) = run.highlight(from, to) else {
                continue;
            };
            let line = Rectangle::new(
                at + Vector::new(x, run.line_top),
                Extent::new(width, run.line_height),
            );
            let Some(visible) = line.intersection(viewport) else {
                continue;
            };
            renderer.with_layer(visible, |renderer| {
                let quad = renderer::Quad {
                    bounds: line,
                    ..renderer::Quad::default()
                };
                renderer.fill_quad(quad, self.fill);
                renderer.fill_paragraph(text, at, self.selected, visible);
            });
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}

/// QTextDocument::adjustSize 选定的换行宽度。`column` 是 80 个字母 x 的宽度，
/// `height` 给出按某个宽度换行后的高度。
fn wrap_width(column: f32, height: impl Fn(f32) -> f32) -> f32 {
    let width = (5. * height(column) * column / 3.).sqrt().floor();
    let width = width.min(column);
    let tall = height(width);
    if width * 3. < 5. * tall {
        (2. * tall * width).sqrt().floor().min(column)
    } else {
        width
    }
}

impl Kit {
    /// 可以选择的文字。`center` 决定各行是否居中。
    pub(crate) fn selectable<'a>(
        self,
        value: impl Into<String>,
        size: Size,
        font: iced::Font,
        color: chat_theme::Rgb,
        center: bool,
    ) -> Ui<'a> {
        let c = self.colors();
        Element::new(Label {
            value: value.into(),
            format: Format {
                size: Some(self.px(size).into()),
                font: Some(font),
                line_height: LineHeight::Absolute(Pixels(Self::wrapped_line(self.px(size)))),
                align_x: if center {
                    Alignment::Center
                } else {
                    Alignment::Default
                },
                ..Format::default()
            },
            color: rgb(color),
            fill: rgb(c.selected),
            selected: rgb(c.text),
        })
    }

    /// Qt 为可选择的文字建议的宽度，超过时换行。
    pub(crate) fn hinted_width(self, value: &str, size: Size, font: iced::Font) -> f32 {
        let column = 80. * self.width("x", size, font).round();
        wrap_width(column, |width| self.lines_height(value, size, font, width))
    }

    /// 按建议宽度换行比按 `width` 换行多出的高度。
    pub(crate) fn hinted_surplus(
        self,
        value: &str,
        size: Size,
        font: iced::Font,
        width: f32,
    ) -> f32 {
        let hinted = self.hinted_width(value, size, font);
        let extra = self.lines_height(value, size, font, hinted)
            - self.lines_height(value, size, font, width);
        extra.max(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mouse::click::Kind::{Double, Single, Triple};

    #[test]
    fn a_double_click_takes_a_word_and_a_triple_click_the_paragraph() {
        let at = Cursor::new(1, 7);
        let line = "hello world";
        let span = |kind| {
            let (from, to) = around(line, at, kind);
            assert_eq!((from.line, to.line), (1, 1));
            &line[from.index..to.index]
        };
        assert_eq!(span(Single), "");
        assert_eq!(span(Double), "world");
        assert_eq!(span(Triple), line);
    }

    #[test]
    fn copied_text_keeps_line_breaks_between_paragraphs() {
        let value = "第一条\n\nthird";
        let (from, to) = everything(value);
        assert_eq!(between(value, from, to), value);
        assert_eq!(
            between(value, Cursor::new(0, 6), Cursor::new(2, 2)),
            "条\n\nth"
        );
    }

    #[test]
    fn short_text_wraps_near_the_width_qt_suggests() {
        let lines = |natural: f32| move |width: f32| (natural / width).ceil() * 18.;
        assert_eq!(wrap_width(480., lines(100.)), 120.);
        assert_eq!(wrap_width(480., lines(2000.)), 268.);
    }
}
