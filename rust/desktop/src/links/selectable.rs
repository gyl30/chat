use super::Action;
use iced::{
    Event, Length, Point, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, clipboard,
        graphics::text::{Paragraph, cosmic_text::Cursor},
        layout, mouse,
        renderer::{self, Renderer as _},
        text::{Difference, Paragraph as _, Renderer as _, Span, Text},
        widget::{Tree, tree},
    },
    keyboard,
    widget::text,
};
use std::sync::Arc;

type Spans = Arc<[Span<'static, String>]>;

pub(super) struct Selectable {
    pub id: i64,
    pub spans: Spans,
    pub on_click: Action,
    pub format: text::Format<iced::Font>,
}

#[derive(Default)]
struct State {
    id: i64,
    spans: Spans,
    paragraph: Paragraph,
    hovered_link: Option<usize>,
    selection: Option<Selection>,
    previous_click: Option<mouse::Click>,
}

struct Selection {
    anchor: Cursor,
    head: Cursor,
    pressed_link: Option<usize>,
    dragging: bool,
}

impl Selection {
    fn range(&self) -> Option<(Cursor, Cursor)> {
        let (a, b) = (self.anchor.min(self.head), self.anchor.max(self.head));
        ((a.line, a.index) != (b.line, b.index)).then_some((a, b))
    }
}

impl Selectable {
    fn same_spans(&self, previous: &Spans) -> bool {
        // iced 的 Span::eq 只比较排版属性，不含链接目标。
        Arc::ptr_eq(previous, &self.spans)
            || (previous.len() == self.spans.len()
                && previous
                    .iter()
                    .zip(self.spans.iter())
                    .all(|(a, b)| a == b && a.link == b.link))
    }

    fn draw_decorations(
        &self,
        state: &State,
        renderer: &mut Renderer,
        defaults: &renderer::Style,
        bounds: Rectangle,
    ) {
        let paragraph = &state.paragraph;
        for (index, span) in self.spans.iter().enumerate() {
            let underline = span.underline || state.hovered_link == Some(index);
            if span.highlight.is_none() && !underline && !span.strikethrough {
                continue;
            }
            for rect in paragraph.span_bounds(index) {
                let rect = rect + (bounds.position() - Point::ORIGIN);
                if let Some(highlight) = span.highlight {
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: rect.expand(span.padding),
                            border: highlight.border,
                            ..Default::default()
                        },
                        highlight.background,
                    );
                }
                let size = span.size.unwrap_or_else(|| paragraph.size()).0;
                let center = rect.center_y();
                let mut line = |y| {
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: Rectangle {
                                y,
                                height: 1.,
                                ..rect
                            },
                            ..Default::default()
                        },
                        span.color.unwrap_or(defaults.text_color),
                    )
                };
                if underline {
                    line(center + size * 0.42);
                }
                if span.strikethrough {
                    line(center);
                }
            }
        }
    }
}

impl Widget<Action, Theme, Renderer> for Selectable {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let format = self.format;
        layout::sized(limits, format.width, format.height, |limits| {
            let text = Text {
                content: self.spans.as_ref(),
                bounds: limits.max(),
                size: format.size.unwrap_or_else(|| renderer.default_size()),
                font: format.font.unwrap_or_else(|| renderer.default_font()),
                line_height: format.line_height,
                align_x: format.align_x,
                align_y: format.align_y,
                shaping: format.shaping,
                wrapping: format.wrapping,
            };
            if state.id != self.id || !self.same_spans(&state.spans) {
                state.id = self.id;
                state.spans = self.spans.clone();
                state.selection = None;
                state.previous_click = None;
                state.hovered_link = None;
                state.paragraph = Paragraph::with_spans(text);
            } else {
                match state.paragraph.compare(text.with_content(())) {
                    Difference::None => {}
                    Difference::Bounds => state.paragraph.resize(text.bounds),
                    Difference::Shape => state.paragraph = Paragraph::with_spans(text),
                }
            }
            state.paragraph.min_bounds()
        })
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let buffer = state.paragraph.buffer();
        let bounds = layout.bounds();
        if matches!(event, Event::Mouse(_)) {
            let link = cursor
                .position_in(bounds)
                .filter(|_| cursor.is_over(*viewport))
                .and_then(|pos| state.paragraph.hit_span(pos))
                .filter(|&i| self.spans.get(i).is_some_and(|s| s.link.is_some()));
            if state.hovered_link != link {
                state.hovered_link = link;
                shell.request_redraw();
            }
        }
        let hit = || {
            let pos = cursor.position()?;
            buffer.hit(pos.x - bounds.x, pos.y - bounds.y)
        };
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let previous = state.selection.take();
                if cursor.is_over(*viewport)
                    && cursor.is_over(bounds)
                    && let Some(anchor) = hit()
                {
                    shell.capture_event();
                    state.selection = Some(Selection {
                        anchor,
                        head: anchor,
                        pressed_link: state.hovered_link,
                        dragging: true,
                    });
                }
                if state.selection.is_none() {
                    state.previous_click = None;
                }
                if previous.is_some() {
                    shell.request_redraw();
                }
            }
            Event::Mouse(
                mouse::Event::CursorMoved { .. }
                | mouse::Event::ButtonReleased(mouse::Button::Left),
            ) => {
                let Some(selection) = &mut state.selection else {
                    return;
                };
                if !selection.dragging {
                    return;
                }
                if let Some(head) = hit()
                    && head != selection.head
                {
                    selection.head = head;
                    shell.request_redraw();
                }
                if matches!(event, Event::Mouse(mouse::Event::ButtonReleased(_))) {
                    selection.dragging = false;
                    shell.capture_event();
                    if selection.range().is_none()
                        && cursor.is_over(bounds)
                        && cursor.is_over(*viewport)
                        && selection.pressed_link == state.hovered_link
                    {
                        if let Some(link) =
                            state.hovered_link.and_then(|i| self.spans[i].link.clone())
                        {
                            state.previous_click = None;
                            shell.publish(Action::Link(link));
                        } else if let Action::Select(id) = self.on_click
                            && let Some(pos) = cursor.position()
                        {
                            let click =
                                mouse::Click::new(pos, mouse::Button::Left, state.previous_click);
                            state.previous_click = Some(click);
                            shell.publish(if click.kind() == mouse::click::Kind::Double {
                                Action::DoubleClick(id)
                            } else {
                                self.on_click.clone()
                            });
                        } else {
                            state.previous_click = None;
                            shell.publish(self.on_click.clone());
                        }
                    } else {
                        state.previous_click = None;
                    }
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if modifiers.command() && key.as_ref() == keyboard::Key::Character("c") =>
            {
                let Some((a, b)) = state.selection.as_ref().and_then(Selection::range) else {
                    return;
                };
                let mut text = String::new();
                for line in a.line..=b.line {
                    if line > a.line {
                        text.push('\n');
                    }
                    let body = buffer.lines[line].text();
                    let start = if line == a.line { a.index } else { 0 };
                    let end = if line == b.line { b.index } else { body.len() };
                    text.push_str(&body[start..end]);
                }
                clipboard.write(clipboard::Kind::Standard, text);
                shell.capture_event();
            }
            Event::Window(iced::window::Event::Unfocused) => {
                if let Some(selection) = &mut state.selection {
                    selection.dragging = false;
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if !bounds.intersects(viewport) {
            return;
        }
        let state = tree.state.downcast_ref::<State>();
        let paragraph = &state.paragraph;
        self.draw_decorations(state, renderer, defaults, bounds);
        if let Some((a, b)) = state.selection.as_ref().and_then(Selection::range) {
            for line in paragraph.buffer().layout_runs() {
                if let Some((x, width)) = line.highlight(a, b) {
                    let bounds = Rectangle {
                        x: bounds.x + x,
                        y: bounds.y + line.line_top,
                        width,
                        height: line.line_height,
                    };
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds,
                            ..Default::default()
                        },
                        theme.palette().primary.scale_alpha(0.32),
                    );
                }
            }
        }
        text::draw(
            renderer,
            defaults,
            bounds,
            paragraph,
            text::Style::default(),
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().hovered_link.is_some() {
            mouse::Interaction::Pointer
        } else if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }
}
