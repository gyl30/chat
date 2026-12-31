use super::{Key, Ui};
use crate::Action;
use iced::{
    Element, Event, Length, Point, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        graphics::text::Paragraph,
        layout::{Limits, Node},
        mouse, overlay, renderer,
        widget::{
            Id, Operation, Tree,
            operation::Focusable,
            tree::{self, Tag},
        },
    },
    keyboard::{self, key::Named},
    widget::text_input,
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

#[derive(Clone, Copy)]
enum Role {
    Track,
    Keys,
    Hold,
    /// 整块内容作为一个 Tab 停留点，例如用方向键移动的列表。
    Area {
        id: &'static str,
        on_focus: fn(bool) -> Action,
        on_key: fn(Named) -> Option<Action>,
    },
    /// 报告里面的输入框是否持有焦点。Esc 不交给输入框，它因此保留焦点。
    Field {
        on_focus: fn(bool) -> Action,
    },
}

struct Intercept<'a> {
    content: Ui<'a>,
    role: Role,
}

#[derive(Default)]
struct Focus {
    held: bool,
    told: bool,
}

impl Focusable for Focus {
    fn is_focused(&self) -> bool {
        self.held
    }
    fn focus(&mut self) {
        self.held = true;
    }
    fn unfocus(&mut self) {
        self.held = false;
    }
}

fn typing(tree: &Tree) -> bool {
    type Input = text_input::State<Paragraph>;
    if tree.tag == Tag::of::<Input>() {
        tree.state.downcast_ref::<Input>().is_focused()
    } else {
        tree.children.iter().any(typing)
    }
}

pub(crate) fn key_area<'a>(
    content: impl Into<Ui<'a>>,
    id: &'static str,
    on_focus: fn(bool) -> Action,
    on_key: fn(Named) -> Option<Action>,
) -> Ui<'a> {
    Element::new(Intercept {
        content: content.into(),
        role: Role::Area {
            id,
            on_focus,
            on_key,
        },
    })
}

pub(crate) fn watch_field<'a>(content: impl Into<Ui<'a>>, on_focus: fn(bool) -> Action) -> Ui<'a> {
    Element::new(Intercept {
        content: content.into(),
        role: Role::Field { on_focus },
    })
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
    fn tag(&self) -> Tag {
        Tag::of::<Focus>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Focus::default())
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
        if let Role::Area { id, .. } = self.role {
            let focus = tree.state.downcast_mut::<Focus>();
            operation.focusable(Some(&Id::new(id)), layout.bounds(), focus);
        }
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
        let pressed = match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key),
                modifiers,
                ..
            }) if modifiers.is_empty() => Some(*key),
            _ => None,
        };
        match (self.role, pressed) {
            (Role::Track, _) => CURSOR.set(cursor.position()),
            (Role::Area { on_key, .. }, Some(key)) if tree.state.downcast_ref::<Focus>().held => {
                if let Some(action) = on_key(key) {
                    shell.publish(action);
                    shell.capture_event();
                    return;
                }
            }
            (Role::Field { .. }, Some(Named::Escape)) if typing(&tree.children[0]) => return,
            _ => {}
        }
        if let (Role::Keys, Event::Keyboard(event)) = (self.role, event) {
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
        if matches!(self.role, Role::Hold) && matches!(event, Event::Keyboard(_)) {
            shell.capture_event();
        }
        let focus = tree.state.downcast_mut::<Focus>();
        let (now, on_focus) = match self.role {
            Role::Area { on_focus, .. } => {
                if matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_))) {
                    focus.held = cursor.is_over(layout.bounds());
                }
                (focus.held, on_focus)
            }
            Role::Field { on_focus } => (typing(&tree.children[0]), on_focus),
            Role::Track | Role::Keys | Role::Hold => return,
        };
        if focus.told != now {
            focus.told = now;
            shell.publish(on_focus(now));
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
