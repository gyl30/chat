//! 合并记录中的一段正文，可以选择文字、打开链接和复制代码。
use super::{
    body::{Body, Position},
    scene::Scene,
};
use crate::{
    Action,
    appearance::rgb,
    kit::{Kit, Spot, input::window_offset},
    view::Ui,
};
use chat_ui_media::rich_text;
use iced::{
    Element, Event, Length, Point, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, clipboard,
        graphics::text::Paragraph,
        layout::{Limits, Node},
        mouse, renderer,
        widget::{Tree, tree},
    },
    keyboard,
};

const DRAG_DISTANCE: f32 = 10.;

#[derive(Clone, Debug)]
pub(crate) enum SnapshotEvent {
    Link(String),
    CopyCode(String),
    Context(Spot, Subject),
}

/// 右键位置上的内容。
#[derive(Clone, Debug, Default)]
pub(crate) struct Subject {
    pub selection: String,
    pub code: Option<String>,
    pub link: Option<String>,
}

struct Snapshot<'a> {
    kit: Kit,
    text: &'a str,
    markdown: bool,
    /// 刚刚复制过的代码。
    copied: Vec<String>,
    on_event: Box<dyn Fn(SnapshotEvent) -> Action + 'a>,
}

#[derive(Default)]
struct State {
    built: Option<(Key, Scene, Body)>,
    copied: Vec<String>,
    selection: Option<Selection>,
    pressed: Option<Point>,
    last_click: Option<mouse::Click>,
}

#[derive(PartialEq)]
struct Key {
    width: f32,
    skin: *const chat_theme::Theme,
    text: String,
    markdown: bool,
}

struct Selection {
    anchor: Position,
    head: Position,
    start: Point,
    dragging: bool,
    held: bool,
    active: bool,
    recolored: Vec<Paragraph>,
}

impl Selection {
    fn range(&self) -> Option<(Position, Position)> {
        let (from, to) = (self.anchor.min(self.head), self.anchor.max(self.head));
        (from < to).then_some((from, to))
    }
}

pub(crate) fn snapshot<'a>(
    kit: Kit,
    text: &'a str,
    markdown: bool,
    copied: Vec<String>,
    on_event: impl Fn(SnapshotEvent) -> Action + 'a,
) -> Ui<'a> {
    Element::new(Snapshot {
        kit,
        text,
        markdown,
        copied,
        on_event: Box::new(on_event),
    })
}

impl State {
    fn body(&self) -> &Body {
        &self.built.as_ref().expect("先排版再处理事件").2
    }

    fn selected(&self) -> String {
        let range = self.selection.as_ref().and_then(Selection::range);
        range.map_or_else(String::new, |(from, to)| self.body().text(from, to))
    }

    fn press(&mut self, kit: Kit, local: Point) {
        self.selection = None;
        self.pressed = Some(local);
        let click = mouse::Click::new(local, mouse::Button::Left, self.last_click);
        self.last_click = Some(click);
        let Some(at) = self.body().at(local) else {
            return;
        };
        let double = click.kind() == mouse::click::Kind::Double;
        let word = if double { self.body().word(at) } else { None };
        let (anchor, head) = word.unwrap_or((at, at));
        let recolored = if double {
            self.body().recolored(kit)
        } else {
            Vec::new()
        };
        self.selection = Some(Selection {
            anchor,
            head,
            start: local,
            dragging: double,
            held: true,
            active: true,
            recolored,
        });
    }

    /// 返回选区是否改变。
    fn drag(&mut self, kit: Kit, local: Point) -> bool {
        let Some((_, _, body)) = &self.built else {
            return false;
        };
        let Some(selection) = self.selection.as_mut().filter(|s| s.held) else {
            return false;
        };
        let moved = local - selection.start;
        if !selection.dragging && moved.x.abs() + moved.y.abs() < DRAG_DISTANCE {
            return false;
        }
        if !selection.dragging {
            selection.dragging = true;
            selection.recolored = body.recolored(kit);
        }
        let head = body.nearest(local).unwrap_or(selection.head);
        std::mem::replace(&mut selection.head, head) != head
    }

    fn release(&mut self, at: Option<Point>) -> Option<SnapshotEvent> {
        let start = self.pressed.take()?;
        if let Some(selection) = &mut self.selection {
            selection.held = false;
            if selection.dragging {
                return None;
            }
        }
        let end = at?;
        let body = self.body();
        if let Some(code) = body.copy(start)
            && body.copy(end) == Some(code)
        {
            return Some(SnapshotEvent::CopyCode(code.into()));
        }
        let link = body.link(start)?;
        (body.link(end) == Some(link)).then(|| SnapshotEvent::Link(link.into()))
    }
}

impl Widget<Action, Theme, Renderer> for Snapshot<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<State>();
        let width = limits.max().width;
        let key = Key {
            width,
            skin: std::ptr::from_ref(self.kit.skin),
            text: self.text.to_owned(),
            markdown: self.markdown,
        };
        let changed = state.built.as_ref().is_none_or(|(known, ..)| *known != key);
        if changed || self.copied != state.copied {
            let scene = Scene::default();
            let (scene, body) = if self.markdown {
                let blocks = rich_text::markdown(self.text);
                Body::markdown(
                    self.kit,
                    scene,
                    Point::ORIGIN,
                    &blocks,
                    &self.copied,
                    width,
                    true,
                )
            } else {
                let runs = rich_text::linked(self.text);
                Body::plain(self.kit, scene, Point::ORIGIN, &runs, width)
            };
            if changed {
                state.selection = None;
                state.pressed = None;
            }
            state.copied.clone_from(&self.copied);
            state.built = Some((key, scene, body));
        }
        Node::new(Size::new(width, state.body().height + 2.))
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
        let bounds = layout.bounds();
        let local = |at: Point| at - (bounds.position() - Point::ORIGIN);
        let over = cursor
            .position_over(bounds)
            .filter(|at| viewport.contains(*at));
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => match over {
                Some(at) => {
                    state.press(self.kit, local(at));
                    shell.request_redraw();
                    shell.capture_event();
                }
                None => {
                    state.pressed = None;
                    if let Some(selection) = &mut state.selection {
                        selection.active = false;
                        selection.held = false;
                    }
                }
            },
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let Some(at) = over else { return };
                let body = state.body();
                let subject = Subject {
                    selection: state.selected(),
                    code: body.code(local(at)).map(str::to_owned),
                    link: body.link(local(at)).map(str::to_owned),
                };
                let spot = Spot {
                    bounds: Rectangle::new(at + window_offset(at), Size::ZERO),
                    cursor: at + window_offset(at),
                };
                shell.publish((self.on_event)(SnapshotEvent::Context(spot, subject)));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(at) = cursor.land().position()
                    && state.drag(self.kit, local(at))
                {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(event) = state.release(over.map(local)) {
                    shell.publish((self.on_event)(event));
                    shell.capture_event();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if modifiers.command() && key.as_ref() == keyboard::Key::Character("c") =>
            {
                let text = state.selected();
                if state.selection.as_ref().is_some_and(|s| s.active) && !text.is_empty() {
                    clipboard.write(clipboard::Kind::Standard, text);
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        let Some(at) = cursor
            .position_over(bounds)
            .filter(|at| viewport.contains(*at))
        else {
            return mouse::Interaction::None;
        };
        let at = at - (bounds.position() - Point::ORIGIN);
        let body = tree.state.downcast_ref::<State>().body();
        if body.copy(at).is_some() || body.link(at).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::Text
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(visible) = bounds.intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<State>();
        let Some((_, scene, body)) = &state.built else {
            return;
        };
        scene.draw(renderer, bounds, visible, None);
        if let Some(selection) = &state.selection
            && let Some(range) = selection.range()
        {
            body.draw_selection(
                renderer,
                bounds.position(),
                visible,
                range,
                &selection.recolored,
                rgb(self.kit.colors().accent),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_activate_when_pressed_and_released_on_the_same_target() {
        let kit = crate::App::default().kit();
        let key = Key {
            width: 400.,
            skin: std::ptr::from_ref(kit.skin),
            text: "https://example.org".into(),
            markdown: false,
        };
        let runs = rich_text::linked(&key.text);
        let (scene, body) = Body::plain(kit, Scene::default(), Point::ORIGIN, &runs, key.width);
        let mut state = State {
            built: Some((key, scene, body)),
            ..Default::default()
        };
        let link = Point::new(5., 8.);
        let blank = Point::new(390., 8.);
        assert!(state.release(Some(link)).is_none());
        state.press(kit, blank);
        assert!(state.release(Some(link)).is_none());
        state.press(kit, link);
        assert!(state.release(Some(blank)).is_none());
        state.last_click = None;
        state.press(kit, link);
        assert!(matches!(
            state.release(Some(link)),
            Some(SnapshotEvent::Link(_))
        ));
        assert!(state.release(Some(link)).is_none());
    }
}
