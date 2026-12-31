//! 合并记录中的一段正文，可以选择文字、打开链接和复制代码。
use super::{
    body::{Body, Position},
    scene::{Scene, Style},
};
use crate::{
    Action,
    appearance::rgb,
    kit::{Kit, Size as Font, Spot, input::window_offset},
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
    CopyCode(usize, String),
    Context(Spot, Subject),
}

/// 右键位置上的内容。
#[derive(Clone, Debug, Default)]
pub(crate) struct Subject {
    pub selection: String,
    pub code: Option<(usize, String)>,
    pub link: Option<String>,
}

struct Snapshot<'a> {
    kit: Kit,
    text: &'a str,
    markdown: bool,
    /// 刚刚复制过的代码块。
    copied: Vec<usize>,
    on_event: Box<dyn Fn(SnapshotEvent) -> Action + 'a>,
}

#[derive(Default)]
struct State {
    built: Option<(Key, Scene, Body)>,
    /// 盖在“复制”上的提示。
    copied: Option<Paragraph>,
    selection: Option<Selection>,
    last_click: Option<mouse::Click>,
}

#[derive(PartialEq)]
struct Key {
    width: f32,
    skin: *const chat_theme::Theme,
    text: String,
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
    copied: Vec<usize>,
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

    /// 松开时是否没有拖动，即一次点按。
    fn release(&mut self) -> bool {
        match &mut self.selection {
            Some(selection) => {
                selection.held = false;
                !selection.dragging
            }
            None => true,
        }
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
        };
        if state.built.as_ref().is_none_or(|(known, ..)| *known != key) {
            let scene = Scene::default();
            let (scene, body) = if self.markdown {
                let blocks = rich_text::markdown(self.text);
                Body::markdown(self.kit, scene, Point::ORIGIN, &blocks, width)
            } else {
                let runs = rich_text::linked(self.text);
                Body::plain(self.kit, scene, Point::ORIGIN, &runs, width)
            };
            state.selection = None;
            state.copied = Some(Style::new(self.kit, Font::Body).line("已复制"));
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
                    if let Some(selection) = &mut state.selection {
                        selection.active = false;
                    }
                }
            },
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                let Some(at) = over else { return };
                let body = state.body();
                let block = body.block(local(at));
                let subject = Subject {
                    selection: state.selected(),
                    code: block.and_then(|block| Some((block, body.block_code(block)?.into()))),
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
                if !state.release() {
                    return;
                }
                let Some(at) = over.map(local) else { return };
                let body = state.body();
                if body.copy(at).is_some()
                    && let Some(block) = body.block(at)
                    && let Some(code) = body.block_code(block)
                {
                    shell.publish((self.on_event)(SnapshotEvent::CopyCode(block, code.into())));
                } else if let Some(link) = body.link(at) {
                    shell.publish((self.on_event)(SnapshotEvent::Link(link.into())));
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
        scene.draw(renderer, bounds, visible);
        for (block, label) in self.copied.iter().zip(state.copied.iter().cycle()) {
            body.draw_copied(
                self.kit,
                renderer,
                bounds.position(),
                visible,
                *block,
                label,
            );
        }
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
