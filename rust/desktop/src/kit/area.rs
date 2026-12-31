use super::{Face, Kit, Size, Ui};
use crate::{Action, appearance::rgb};
use iced::{
    Color, Element, Event, Length, Padding, Pixels, Rectangle, Size as Extent, Vector,
    advanced::{
        Clipboard, InputMethod, Layout, Renderer as _, Shell, Widget,
        layout::{self, Limits},
        mouse, overlay,
        renderer::{self, Quad},
        text::highlighter::PlainText,
        widget::{
            Id, Operation, Tree,
            operation::{Focusable, Scrollable, scrollable::AbsoluteOffset},
            tree::{self, Tag},
        },
    },
    border,
    widget::{
        TextEditor, container,
        text::LineHeight,
        text_editor::{self, Content},
    },
    window,
};

pub type Editor<'a> = TextEditor<'a, PlainText, Action, iced::Theme, iced::Renderer>;
type Paint<'a> = Box<dyn Fn(bool, bool) -> Face + 'a>;

/// 多行输入框的外框。内容超出时滚动，光标移动后始终留在可见范围内。
struct Area<'a> {
    content: Ui<'a>,
    /// 光标所在的行和列，变化后把它滚动到可见范围。
    caret: (usize, usize),
    paint: Paint<'a>,
    /// 平时和聚焦时的下划线颜色，聚焦时加粗。
    underline: Option<[Color; 2]>,
}

#[derive(Default)]
struct State {
    caret: Option<(usize, usize)>,
    follow: bool,
    focused: bool,
    shown: Option<(bool, bool)>,
}

/// 查询输入框是否聚焦，并按需要滚动。
#[derive(Default)]
struct Probe {
    focused: bool,
    scroll: f32,
}

impl Operation for Probe {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn focusable(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Focusable) {
        self.focused |= state.is_focused();
    }

    fn scrollable(
        &mut self,
        _: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        _: Vector,
        state: &mut dyn Scrollable,
    ) {
        if self.scroll != 0. {
            let offset = AbsoluteOffset {
                x: 0.,
                y: self.scroll,
            };
            state.scroll_by(offset, bounds, content);
        }
    }
}

/// 光标超出可见范围时需要滚动的距离。
fn overflow(caret: Rectangle, view: Rectangle, margin: f32) -> f32 {
    let above = caret.y - margin - view.y;
    let below = caret.y + caret.height + margin - view.y - view.height;
    if above < 0. { above } else { below.max(0.) }
}

impl Widget<Action, iced::Theme, iced::Renderer> for Area<'_> {
    fn tag(&self) -> Tag {
        Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.caret.replace(self.caret) != Some(self.caret) {
            state.follow = true;
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Extent<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let state = tree.state.downcast_mut::<State>();
        let hovered = cursor.is_over(layout.bounds());
        if !matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            if state.shown.is_some_and(|shown| shown.0 != hovered) {
                shell.request_redraw();
            }
            return;
        }
        let mut probe = Probe::default();
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, &mut probe);
        state.focused = probe.focused;
        state.shown = Some((hovered, probe.focused));
        if !probe.focused || !std::mem::take(&mut state.follow) {
            return;
        }
        if let InputMethod::Enabled { cursor: caret, .. } = shell.input_method_mut() {
            probe.scroll = overflow(*caret, layout.bounds(), 4.);
            if probe.scroll != 0. {
                caret.y -= probe.scroll;
                self.content.as_widget_mut().operate(
                    &mut tree.children[0],
                    layout,
                    renderer,
                    &mut probe,
                );
                shell.request_redraw();
            }
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let face = (self.paint)(cursor.is_over(bounds), state.focused);
        face.draw(renderer, bounds);
        if let Some([idle, focus]) = self.underline {
            let (height, color) = if state.focused {
                (2., focus)
            } else {
                (1., idle)
            };
            let bounds = Rectangle {
                y: bounds.y + bounds.height - height,
                height,
                ..bounds
            };
            let line = Quad {
                bounds,
                ..Quad::default()
            };
            renderer.fill_quad(line, color);
        }
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Action, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl Kit {
    /// 与 Qt 的 QPlainTextEdit 一致的多行输入框，高度固定。`make` 用来补充 id 和回调。
    pub(crate) fn area<'a>(
        self,
        placeholder: &'a str,
        content: &'a Content,
        height: f32,
        make: impl FnOnce(Editor<'a>) -> Editor<'a>,
    ) -> Ui<'a> {
        self.area_frame(
            placeholder,
            content,
            [height, height],
            Padding::new(7.).horizontal(10.),
            make,
            move |hovered, focused| self.area_face(hovered, focused),
        )
    }

    /// 高度在 `heights` 给出的范围内随内容变化，外框由 `paint` 按悬停和聚焦决定。
    pub(crate) fn area_frame<'a>(
        self,
        placeholder: &'a str,
        content: &'a Content,
        heights: [f32; 2],
        padding: Padding,
        make: impl FnOnce(Editor<'a>) -> Editor<'a>,
        paint: impl Fn(bool, bool) -> Face + 'a,
    ) -> Ui<'a> {
        Element::new(self.area_parts(placeholder, content, heights, padding, make, paint))
    }

    /// 没有外框的多行输入框，`underline` 决定是否画下划线。
    pub(crate) fn area_line<'a>(
        self,
        placeholder: &'a str,
        content: &'a Content,
        heights: [f32; 2],
        padding: Padding,
        underline: bool,
        make: impl FnOnce(Editor<'a>) -> Editor<'a>,
    ) -> Ui<'a> {
        let c = self.colors();
        let mut area = self.area_parts(placeholder, content, heights, padding, make, |_, _| {
            Face::default()
        });
        area.underline = underline.then(|| [rgb(c.border_strong).scale_alpha(0.25), rgb(c.accent)]);
        Element::new(area)
    }

    fn area_parts<'a>(
        self,
        placeholder: &'a str,
        content: &'a Content,
        heights: [f32; 2],
        padding: Padding,
        make: impl FnOnce(Editor<'a>) -> Editor<'a>,
        paint: impl Fn(bool, bool) -> Face + 'a,
    ) -> Area<'a> {
        let c = self.colors();
        let caret = content.cursor().position;
        let editor = iced::widget::text_editor(content)
            .placeholder(placeholder)
            .font(self.regular_font())
            .size(self.px(Size::Body))
            .line_height(LineHeight::Absolute(Pixels(Self::wrapped_line(
                self.px(Size::Body),
            ))))
            .padding(padding)
            .height(Length::Shrink)
            .min_height(heights[0] - padding.y())
            .style(move |_, status| text_editor::Style {
                background: Color::TRANSPARENT.into(),
                border: border::rounded(0),
                placeholder: rgb(c.text_muted),
                value: rgb(if status == text_editor::Status::Disabled {
                    c.text_muted
                } else {
                    c.text
                }),
                selection: self.selection(),
            });
        let content = container(self.scroll(make(editor))).max_height(heights[1]);
        Area {
            content: content.into(),
            caret: (caret.line, caret.column),
            paint: Box::new(paint),
            underline: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Point;

    #[test]
    fn the_view_moves_only_when_the_caret_leaves_it() {
        let view = Rectangle::new(Point::new(0., 100.), Extent::new(200., 60.));
        let caret = |y| Rectangle::new(Point::new(5., y), Extent::new(1., 20.));
        assert_eq!(overflow(caret(110.), view, 4.), 0.);
        assert_eq!(overflow(caret(150.), view, 4.), 14.);
        assert_eq!(overflow(caret(90.), view, 4.), -14.);
    }
}
