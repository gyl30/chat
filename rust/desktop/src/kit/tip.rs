//! 悬停提示。停留一段时间后出现在指针右下方，之后不跟随指针移动，与 Qt 相同。
use super::{Face, Kit, Size, Ui};
use crate::{Action, appearance::rgb};
use iced::{
    Element, Event, Length, Point, Rectangle, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        layout::{Limits, Node},
        mouse, overlay, renderer,
        widget::{Operation, Tree, tree},
    },
    border,
    time::Instant,
    widget::container,
    window,
};
use std::time::Duration;

pub(crate) const DELAY: Duration = Duration::from_millis(700);
/// 提示与指针的距离。
const OFFSET: Vector = Vector::new(2., 24.);
/// 右侧放不下时，提示移到指针左边，两者相隔这么远。
const FLIP_GAP: f32 = 2.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    #[default]
    Idle,
    Waiting(Instant, Point),
    Open(Point),
    /// 按下按键后不再显示，直到指针离开。
    Quiet,
}

struct Tip<'a> {
    content: Ui<'a>,
    hint: Ui<'a>,
}

impl Kit {
    pub(crate) fn tooltip<'a>(
        self,
        content: impl Into<Ui<'a>>,
        hint: impl Into<std::borrow::Cow<'a, str>>,
    ) -> Ui<'a> {
        let hint = hint.into();
        if hint.is_empty() {
            return content.into();
        }
        Element::new(Tip {
            content: content.into(),
            hint: self.tip_label(hint, f32::INFINITY),
        })
    }

    fn tip_label<'a>(self, hint: std::borrow::Cow<'a, str>, max_width: f32) -> Ui<'a> {
        let c = self.colors();
        let radius = self.metrics().radius.medium;
        let (face, padding) = match self.classic() {
            Some(skin) => (skin.tooltip.face(0.), [8.5, 11.]),
            None => (
                Face {
                    background: Some(rgb(c.panel).into()),
                    border: border::rounded(radius).width(1).color(rgb(c.border)),
                    ..Face::default()
                },
                [18.5, 23.],
            ),
        };
        // Qt 的提示使用程序的默认字号，不受主题影响。
        let hint = self
            .text(hint, Size::Body)
            .size(13)
            .line_height(iced::Pixels(19.));
        container(hint)
            .padding(padding)
            .max_width(max_width)
            .style(move |_| face.container())
            .into()
    }
}

/// 自绘控件的局部提示，与普通控件共用文字、样式及避让规则。
pub(crate) struct InlineTip {
    hint: Ui<'static>,
    tree: Tree,
}

impl InlineTip {
    pub(crate) fn new(kit: Kit, text: String) -> Self {
        let hint = kit.tip_label(text.into(), 480.);
        let tree = Tree::new(&hint);
        Self { hint, tree }
    }

    pub(crate) fn overlay(
        &mut self,
        cursor: Point,
    ) -> overlay::Element<'_, Action, iced::Theme, iced::Renderer> {
        overlay::Element::new(Box::new(Shown {
            hint: &mut self.hint,
            tree: &mut self.tree,
            cursor,
        }))
    }
}

fn place(cursor: Point, size: iced::Size, window: iced::Size) -> Point {
    let mut at = cursor + OFFSET;
    if at.x + size.width > window.width {
        at.x = cursor.x - FLIP_GAP - size.width;
    }
    if at.y + size.height > window.height {
        at.y = cursor.y - FLIP_GAP - size.height;
    }
    Point::new(at.x.max(0.).floor(), at.y.max(0.).floor())
}

impl Widget<Action, iced::Theme, iced::Renderer> for Tip<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content), Tree::new(&self.hint)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.content, &self.hint]);
    }

    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &Limits) -> Node {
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
        let state = tree.state.downcast_mut::<State>();
        let over = cursor
            .position_over(layout.bounds())
            .filter(|at| viewport.contains(*at));
        let next = match (event, over) {
            (Event::Mouse(_) | Event::Window(window::Event::RedrawRequested(_)), None) => {
                State::Idle
            }
            (
                Event::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. })
                | Event::Keyboard(iced::keyboard::Event::KeyPressed { .. }),
                Some(_),
            ) => State::Quiet,
            (Event::Mouse(mouse::Event::CursorMoved { .. }), Some(at)) => match *state {
                State::Idle | State::Waiting(..) => State::Waiting(Instant::now(), at),
                shown => shown,
            },
            (Event::Window(window::Event::RedrawRequested(_)), Some(at)) => match *state {
                State::Idle => State::Waiting(Instant::now(), at),
                State::Waiting(since, at) if since.elapsed() >= DELAY => State::Open(at),
                other => other,
            },
            _ => *state,
        };
        if let State::Waiting(since, _) = next {
            shell.request_redraw_at(since + DELAY);
        }
        if matches!(next, State::Open(_)) != matches!(*state, State::Open(_)) {
            shell.invalidate_layout();
            shell.request_redraw();
        }
        *state = next;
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
        let state = *tree.state.downcast_ref::<State>();
        let [content_tree, hint_tree] = tree.children.as_mut_slice() else {
            return None;
        };
        let content = self.content.as_widget_mut().overlay(
            content_tree,
            layout,
            renderer,
            viewport,
            translation,
        );
        let State::Open(at) = state else {
            return content;
        };
        let hint = overlay::Element::new(Box::new(Shown {
            hint: &mut self.hint,
            tree: hint_tree,
            cursor: at + translation,
        }));
        Some(overlay::Group::with_children(content.into_iter().chain([hint]).collect()).overlay())
    }
}

struct Shown<'a, 'b> {
    hint: &'b mut Ui<'a>,
    tree: &'b mut Tree,
    cursor: Point,
}

impl overlay::Overlay<Action, iced::Theme, iced::Renderer> for Shown<'_, '_> {
    fn layout(&mut self, renderer: &iced::Renderer, window: iced::Size) -> Node {
        let limits = Limits::new(iced::Size::ZERO, window);
        let node = self
            .hint
            .as_widget_mut()
            .layout(self.tree, renderer, &limits);
        let at = place(self.cursor, node.size(), window);
        node.move_to(at)
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
    ) {
        self.hint.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            mouse::Cursor::Unavailable,
            &layout.bounds(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_moves_to_the_other_side_when_there_is_no_room() {
        let (size, window) = (iced::Size::new(148., 36.), iced::Size::new(1280., 860.));
        let at = |x, y| place(Point::new(x, y), size, window);
        assert_eq!(at(100., 40.), Point::new(102., 64.));
        assert_eq!(at(1148., 48.), Point::new(998., 72.));
        assert_eq!(at(100., 850.), Point::new(102., 812.));
    }
}
