use super::{Key, Ui};
use crate::Action;
use iced::{
    Element, Event, Length, Point, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        layout::{Limits, Node},
        mouse, overlay, renderer,
        widget::{Operation, Tree},
    },
    keyboard::{self, key::Named},
};
use std::cell::Cell;

thread_local! {
    static CURSOR: Cell<Option<Point>> = const { Cell::new(None) };
}

/// 滚动区域里的控件收到的坐标带有滚动偏移。
/// 用窗口坐标下的指针位置算出这个偏移，再把控件位置换回窗口坐标。
pub(crate) fn window_offset(local: Point) -> Vector {
    CURSOR.get().map_or(Vector::ZERO, |global| global - local)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Track,
    Keys,
    Hold,
}

struct Intercept<'a> {
    content: Ui<'a>,
    role: Role,
}

/// 包在整个窗口外面，记录指针在窗口中的位置。
pub(crate) fn track<'a>(content: impl Into<Ui<'a>>) -> Ui<'a> {
    Element::new(Intercept {
        content: content.into(),
        role: Role::Track,
    })
}

/// 菜单打开期间独占键盘，方向键和回车交给菜单，其余按键不再传给下层。
pub(crate) fn capture_keys<'a>(content: impl Into<Ui<'a>>) -> Ui<'a> {
    Element::new(Intercept {
        content: content.into(),
        role: Role::Keys,
    })
}

/// 面板打开期间按键先交给面板里的控件，剩下的不再传给下层。
pub(crate) fn hold_keys<'a>(content: impl Into<Ui<'a>>) -> Ui<'a> {
    Element::new(Intercept {
        content: content.into(),
        role: Role::Hold,
    })
}

impl Widget<Action, iced::Theme, iced::Renderer> for Intercept<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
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
        if self.role == Role::Track {
            CURSOR.set(cursor.position());
        } else if self.role == Role::Keys
            && let Event::Keyboard(event) = event
        {
            if let keyboard::Event::KeyPressed { key, .. } = event {
                let key = match key.as_ref() {
                    keyboard::Key::Named(Named::ArrowUp) => Some(Key::Up),
                    keyboard::Key::Named(Named::ArrowDown) => Some(Key::Down),
                    keyboard::Key::Named(Named::ArrowLeft) => Some(Key::Left),
                    keyboard::Key::Named(Named::ArrowRight) => Some(Key::Right),
                    keyboard::Key::Named(Named::Enter) => Some(Key::Enter),
                    _ => None,
                };
                if let Some(key) = key {
                    shell.publish(Action::PopupKey(key));
                }
            }
            shell.capture_event();
            return;
        }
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
        if self.role == Role::Hold && matches!(event, Event::Keyboard(_)) {
            shell.capture_event();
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
