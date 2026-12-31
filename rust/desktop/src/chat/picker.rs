//! 选择消息时接管列表中的鼠标：点按、拖动，以及拖出边缘时滚动。
use super::*;
use iced::{
    Event, Length, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer,
        widget::{Id, Operation, Tree, tree},
    },
};

const STEP: f32 = 24.;

pub(super) struct Picker<'a> {
    pub content: Ui<'a>,
    /// 可以选择的消息，不在选择时为空。
    pub rows: Vec<(Id, i64)>,
    pub active: bool,
}

struct Find<'a> {
    rows: &'a [(Id, i64)],
    y: f32,
    found: Option<i64>,
}

impl Operation for Find<'_> {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if (bounds.y..bounds.y + bounds.height).contains(&self.y)
            && let Some((_, message)) = self.rows.iter().find(|(row, _)| Some(row) == id)
        {
            self.found = Some(*message);
        }
    }
}

impl Picker<'_> {
    fn row_at(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        y: f32,
    ) -> Option<i64> {
        let mut find = Find {
            rows: &self.rows,
            y,
            found: None,
        };
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.children().next()?,
            renderer,
            &mut find,
        );
        find.found
    }
}

impl Widget<Action, Theme, iced::Renderer> for Picker<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<bool>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(false)
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let content = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(content.size(), vec![content])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(inner) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], inner, renderer, operation);
        }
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
        use mouse::{Button, Event as Mouse};
        let mut publish = |event| shell.publish(Action::Chat(ChatAction::Pick(event)));
        match event {
            Event::Mouse(Mouse::ButtonPressed(Button::Left))
                if self.active && cursor.is_over(*viewport) =>
            {
                let at = cursor.position().unwrap_or_default();
                if let Some(id) = self.row_at(tree, layout, renderer, at.y) {
                    publish(Pick::Press(id));
                    *tree.state.downcast_mut::<bool>() = true;
                }
                shell.capture_event();
                return;
            }
            Event::Mouse(Mouse::CursorMoved { .. }) if *tree.state.downcast_ref::<bool>() => {
                if let Some(at) = cursor.land().position() {
                    let bottom = viewport.y + viewport.height;
                    if at.y < viewport.y {
                        publish(Pick::Scroll(-STEP));
                    } else if at.y >= bottom {
                        publish(Pick::Scroll(STEP));
                    }
                    let y = at.y.clamp(viewport.y, bottom - 1.);
                    if let Some(id) = self.row_at(tree, layout, renderer, y) {
                        publish(Pick::Over(id));
                    }
                }
            }
            Event::Mouse(Mouse::ButtonReleased(Button::Left)) => {
                if std::mem::take(tree.state.downcast_mut::<bool>()) {
                    publish(Pick::Release);
                    shell.capture_event();
                    return;
                }
            }
            _ => {}
        }
        if let Some(inner) = layout.children().next() {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                inner,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(inner) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                inner,
                cursor,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        layout
            .children()
            .next()
            .map_or_else(Default::default, |inner| {
                self.content.as_widget().mouse_interaction(
                    &tree.children[0],
                    inner,
                    cursor,
                    viewport,
                    renderer,
                )
            })
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Action, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next()?,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<Picker<'a>> for Ui<'a> {
    fn from(picker: Picker<'a>) -> Self {
        Element::new(picker)
    }
}
