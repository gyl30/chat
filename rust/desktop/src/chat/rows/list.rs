use super::{Event as RowEvent, Gesture, Part, Row, Target, body::Position, bubble::Built, poll};
use crate::{
    Action,
    appearance::rgb,
    kit::{Kit, Size, Spot, input::window_offset},
    reading,
    records::card::{Choice, Mark},
};
use iced::{
    Event, Length, Point, Rectangle, Renderer, Size as Extent, Theme, Vector,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget, clipboard,
        graphics::{
            geometry::{Frame, Renderer as _},
            text::Paragraph,
        },
        layout::{Limits, Node},
        mouse, overlay,
        renderer::{self, Quad},
        text::{Paragraph as _, Renderer as _},
        widget::{Operation, Tree, tree},
    },
    border, keyboard, window,
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const TIP_DELAY: Duration = Duration::from_millis(700);
const DRAG_DISTANCE: f32 = 10.;

/// 整个消息列表。每行的排版保存在控件状态里，内容不变就不重新计算，
/// 看不见的行不参与绘制。
pub struct List<'a> {
    kit: Kit,
    rows: Vec<(u64, Row<'a>)>,
    /// 菜单打开时仍突出显示原来指着的消息。
    held: bool,
}

#[derive(Default)]
struct State {
    built: HashMap<Target, (u64, Built)>,
    /// 各行顶部的位置，末尾另有总高度。
    tops: Vec<f32>,
    width: f32,
    skin: Option<*const chat_theme::Theme>,
    hovered: Option<(usize, Part)>,
    pressed: Option<(Target, Part)>,
    selection: Option<Selection>,
    last_click: Option<mouse::Click>,
    tip: Option<Tip>,
}

struct Selection {
    target: Target,
    anchor: Position,
    head: Position,
    /// 按下的位置。移动一段距离后才开始选择。
    start: Point,
    dragging: bool,
    held: bool,
    /// 点按列表以外的地方后，复制键交给别的控件。
    active: bool,
    recolored: Vec<Paragraph>,
}

impl Selection {
    fn range(&self) -> Option<(Position, Position)> {
        if self.anchor < self.head {
            Some((self.anchor, self.head))
        } else if self.head < self.anchor {
            Some((self.head, self.anchor))
        } else {
            None
        }
    }
}

struct Tip {
    text: String,
    at: Point,
    due: Instant,
    label: Option<Paragraph>,
}

impl<'a> List<'a> {
    pub fn new(kit: Kit, rows: Vec<Row<'a>>, held: bool) -> Self {
        Self {
            kit,
            rows: rows.into_iter().map(|row| (row.signature(), row)).collect(),
            held,
        }
    }

    fn choosing(&self) -> bool {
        self.rows
            .first()
            .is_some_and(|(_, row)| row.choice.is_some())
    }
}

impl State {
    fn row_at(&self, y: f32) -> Option<usize> {
        let count = self.tops.len().checked_sub(1)?;
        let index = self.tops.partition_point(|&top| top <= y).checked_sub(1)?;
        (index < count).then_some(index)
    }

    fn selected_text(&self, target: Option<Target>) -> String {
        let Some(selection) = &self.selection else {
            return String::new();
        };
        if target.is_some_and(|target| target != selection.target) {
            return String::new();
        }
        match (selection.range(), self.built.get(&selection.target)) {
            (Some((from, to)), Some((_, built))) => built.body().text(from, to),
            _ => String::new(),
        }
    }
}

impl List<'_> {
    /// 指针下的行、行内坐标和所在部分。
    fn find(&self, state: &State, bounds: Rectangle, point: Point) -> Option<Found> {
        let index = state.row_at(point.y - bounds.y)?;
        let target = self.rows[index].1.target;
        let local = Point::new(point.x - bounds.x, point.y - bounds.y - state.tops[index]);
        let built = &state.built.get(&target)?.1;
        if built.separated(local) {
            return None;
        }
        let (part, tip) = built.part(local);
        Some(Found {
            index,
            target,
            local,
            part,
            tip,
        })
    }

    fn publish(
        &self,
        state: &State,
        shell: &mut Shell<'_, Action>,
        bounds: Rectangle,
        cursor: Point,
        found: &Found,
        gesture: Gesture,
    ) {
        let row = Vector::new(bounds.x, bounds.y + state.tops[found.index]);
        let area = state.built[&found.target]
            .1
            .area(&found.part)
            .map_or(Rectangle::new(cursor, Extent::ZERO), |area| area + row);
        let offset = window_offset(cursor);
        shell.publish(Action::Row(RowEvent {
            gesture,
            target: found.target,
            part: if self.choosing() {
                Part::Background
            } else {
                found.part.clone()
            },
            spot: Spot {
                bounds: area + offset,
                cursor: cursor + offset,
            },
            selection: state.selected_text(Some(found.target)),
        }));
    }

    fn pressed(
        &self,
        state: &mut State,
        shell: &mut Shell<'_, Action>,
        bounds: Rectangle,
        cursor: Point,
    ) {
        if state.selection.take().is_some() {
            shell.request_redraw();
        }
        let Some(found) = self.find(state, bounds, cursor) else {
            return;
        };
        shell.capture_event();
        let click = mouse::Click::new(cursor, mouse::Button::Left, state.last_click);
        state.last_click = Some(click);
        state.pressed = Some((found.target, found.part.clone()));
        if self.choosing() {
            return;
        }
        let double = click.kind() == mouse::click::Kind::Double;
        let built = &state.built[&found.target].1;
        let body = built.body();
        if let Some(at) = body.at(found.local - built.body_origin()) {
            let word = if double { body.word(at) } else { None };
            let (anchor, head) = word.unwrap_or((at, at));
            state.selection = Some(Selection {
                target: found.target,
                anchor,
                head,
                start: cursor,
                dragging: double,
                held: true,
                active: true,
                recolored: if double {
                    body.recolored(self.kit)
                } else {
                    Vec::new()
                },
            });
            shell.request_redraw();
        } else if double {
            self.publish(state, shell, bounds, cursor, &found, Gesture::Double);
        }
    }

    fn dragged(
        &self,
        state: &mut State,
        shell: &mut Shell<'_, Action>,
        bounds: Rectangle,
        cursor: Point,
    ) {
        let Some(selection) = state.selection.as_mut().filter(|s| s.held) else {
            return;
        };
        let moved = cursor - selection.start;
        if !selection.dragging && moved.x.abs() + moved.y.abs() < DRAG_DISTANCE {
            return;
        }
        let Some(index) = self
            .rows
            .iter()
            .position(|(_, row)| row.target == selection.target)
        else {
            return;
        };
        let built = &state.built[&selection.target].1;
        if !selection.dragging {
            selection.dragging = true;
            selection.recolored = built.body().recolored(self.kit);
        }
        let origin = Vector::new(bounds.x, bounds.y + state.tops[index]) + built.body_origin();
        if let Some(head) = built.body().nearest(cursor - origin)
            && head != selection.head
        {
            selection.head = head;
            shell.request_redraw();
        }
    }

    fn released(
        &self,
        state: &mut State,
        shell: &mut Shell<'_, Action>,
        bounds: Rectangle,
        cursor: Option<Point>,
    ) {
        let pressed = state.pressed.take();
        let mut dragged = false;
        if let Some(selection) = &mut state.selection {
            selection.held = false;
            dragged = selection.dragging;
        }
        if dragged {
            return;
        }
        let Some(cursor) = cursor else { return };
        let Some(found) = self.find(state, bounds, cursor) else {
            return;
        };
        if pressed != Some((found.target, found.part.clone())) {
            return;
        }
        if let Part::Solution(text) = &found.part
            && !self.choosing()
        {
            state.tip = Some(Tip {
                text: text.clone(),
                at: cursor,
                due: Instant::now(),
                label: None,
            });
            shell.request_redraw();
            return;
        }
        self.publish(state, shell, bounds, cursor, &found, Gesture::Press);
    }

    fn hover(
        &self,
        state: &mut State,
        shell: &mut Shell<'_, Action>,
        found: Option<Found>,
        cursor: Option<Point>,
    ) {
        let tip = found
            .as_ref()
            .and_then(|found| found.tip.clone())
            .filter(|_| !self.choosing());
        let hovered = found.map(|found| (found.index, found.part));
        let same = state.hovered == hovered;
        if !same {
            state.hovered = hovered;
            shell.request_redraw();
        }
        match (tip, cursor) {
            (Some(text), Some(at)) => {
                let shown = state
                    .tip
                    .as_ref()
                    .is_some_and(|tip| same && tip.label.is_some());
                if !shown {
                    let due = Instant::now() + TIP_DELAY;
                    state.tip = Some(Tip {
                        text,
                        at,
                        due,
                        label: None,
                    });
                    shell.request_redraw_at(due);
                }
            }
            _ if !same || state.tip.as_ref().is_some_and(|tip| tip.label.is_none()) => {
                state.tip = None;
            }
            _ => {}
        }
    }
}

struct Found {
    index: usize,
    target: Target,
    local: Point,
    part: Part,
    tip: Option<String>,
}

impl Widget<Action, Theme, Renderer> for List<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Extent<Length> {
        Extent::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<State>();
        let width = limits.max().width;
        let skin = std::ptr::from_ref(self.kit.skin);
        if state.width != width || state.skin != Some(skin) {
            state.width = width;
            state.skin = Some(skin);
            state.built.clear();
        }
        let mut previous = std::mem::take(&mut state.built);
        state.tops.clear();
        let mut top = 0.;
        for (signature, row) in &self.rows {
            state.tops.push(top);
            let built = match previous.remove(&row.target) {
                Some((known, built)) if known == *signature => built,
                _ => {
                    if let Some(selection) = &state.selection
                        && selection.target == row.target
                    {
                        state.selection = None;
                    }
                    row.build(self.kit, width)
                }
            };
            top += built.height;
            state.built.insert(row.target, (*signature, built));
        }
        state.tops.push(top);
        if state
            .selection
            .as_ref()
            .is_some_and(|s| !state.built.contains_key(&s.target))
        {
            state.selection = None;
        }
        Node::new(Extent::new(width, top))
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        for (index, (_, row)) in self.rows.iter().enumerate() {
            if let Target::Message(id) = row.target {
                let top = state.tops[index];
                let area = Rectangle {
                    y: bounds.y + top,
                    height: state.tops[index + 1] - top,
                    ..bounds
                };
                operation.container(Some(&reading::bubble(id)), area);
            }
        }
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
        let over = cursor.position().filter(|_| cursor.is_over(*viewport));
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft)
            | Event::Window(window::Event::RedrawRequested(_))
                if self.held => {}
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                let found = over.and_then(|at| self.find(state, bounds, at));
                self.hover(state, shell, found, over);
                if let Some(at) = cursor.land().position() {
                    self.dragged(state, shell, bounds, at);
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { .. }) => state.tip = None,
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                state.tip = None;
                let Some(at) = over else {
                    if let Some(selection) = &mut state.selection {
                        selection.active = false;
                    }
                    return;
                };
                match button {
                    mouse::Button::Left => self.pressed(state, shell, bounds, at),
                    mouse::Button::Right => {
                        if let Some(found) = self.find(state, bounds, at) {
                            self.publish(state, shell, bounds, at, &found, Gesture::Context);
                            shell.capture_event();
                        }
                    }
                    _ => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                self.released(state, shell, bounds, over);
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if modifiers.command() && key.as_ref() == keyboard::Key::Character("c") =>
            {
                let text = state.selected_text(None);
                if state.selection.as_ref().is_some_and(|s| s.active) && !text.is_empty() {
                    clipboard.write(clipboard::Kind::Standard, text);
                    shell.capture_event();
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) => {
                // 滚动时指针没有移动，指着的消息却变了。
                let found = over.and_then(|at| self.find(state, bounds, at));
                if state.hovered != found.as_ref().map(|f| (f.index, f.part.clone())) {
                    self.hover(state, shell, found, None);
                }
                if let Some(tip) = &mut state.tip
                    && tip.label.is_none()
                {
                    if tip.due <= *now {
                        let style = super::scene::Style::new(self.kit, Size::Body);
                        tip.label = Some(style.wrapped(&tip.text, 480.));
                        shell.invalidate_layout();
                        shell.request_redraw();
                    } else {
                        shell.request_redraw_at(tip.due);
                    }
                }
            }
            _ => {}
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
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let Some(visible) = bounds.intersection(viewport) else {
            return;
        };
        let c = self.kit.colors();
        let first = state.row_at(visible.y - bounds.y).unwrap_or(0);
        for (index, (_, row)) in self.rows.iter().enumerate().skip(first) {
            let top = bounds.y + state.tops[index];
            if top >= visible.y + visible.height {
                break;
            }
            let built = &state.built[&row.target].1;
            let area = Rectangle {
                y: top,
                height: built.height,
                ..bounds
            };
            for (ground, color) in &built.ground {
                let quad = Quad {
                    bounds: *ground + (area.position() - Point::ORIGIN),
                    ..Default::default()
                };
                renderer.fill_quad(quad, *color);
            }
            let hovered = state.hovered.as_ref().filter(|(over, _)| *over == index);
            if hovered.is_some() && row.choice != Some(true) {
                renderer.fill_quad(
                    Quad {
                        bounds: Rectangle {
                            y: top + built.banner,
                            height: built.height - built.banner,
                            ..area
                        },
                        ..Default::default()
                    },
                    rgb(c.text).scale_alpha(self.kit.skin.opacity.message_hover),
                );
            }
            built.draw(renderer, area, visible);
            if let Some((_, part @ Part::Option(_))) = hovered
                && let Some(option) = built.area(part)
            {
                let square = row.message["poll"]["multiple"] == true;
                let free = |choice: &Choice<'_>| {
                    choice.mark == Mark::None && *part == Part::Option(choice.position)
                };
                if row
                    .poll
                    .as_ref()
                    .is_some_and(|card| card.options.iter().any(free))
                {
                    let mut frame = Frame::new(renderer, area.size());
                    poll::hovered_ring(self.kit, option, square).draw(&mut frame);
                    let geometry = frame.into_geometry();
                    renderer.with_translation(area.position() - Point::ORIGIN, |renderer| {
                        renderer.draw_geometry(geometry);
                    });
                }
            }
            if let Some(selection) = &state.selection
                && selection.target == row.target
                && let Some(range) = selection.range()
            {
                built.body().draw_selection(
                    renderer,
                    area.position() + built.body_origin(),
                    visible,
                    range,
                    &selection.recolored,
                    rgb(c.accent),
                );
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        _: Layout<'b>,
        _: &Renderer,
        _: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Action, Theme, Renderer>> {
        let tip = tree.state.downcast_ref::<State>().tip.as_ref()?;
        let label = tip.label.as_ref()?;
        Some(overlay::Element::new(Box::new(Bubble {
            kit: self.kit,
            label,
            at: tip.at + translation,
        })))
    }
}

/// 跟随指针的说明文字。
struct Bubble<'a> {
    kit: Kit,
    label: &'a Paragraph,
    at: Point,
}

const TIP_PADDING: Vector = Vector::new(10., 6.);

impl overlay::Overlay<Action, Theme, Renderer> for Bubble<'_> {
    fn layout(&mut self, _: &Renderer, window: Extent) -> Node {
        let text = self.label.min_bounds();
        let size = Extent::new(
            text.width.ceil() + 2. * TIP_PADDING.x,
            text.height + 2. * TIP_PADDING.y,
        );
        let below = self.at + Vector::new(2., 16.);
        let y = if below.y + size.height > window.height {
            self.at.y - size.height - 4.
        } else {
            below.y
        };
        Node::new(size).move_to(Point::new(
            below.x.min(window.width - size.width).max(0.),
            y.max(0.),
        ))
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
    ) {
        let c = self.kit.colors();
        let bounds = layout.bounds();
        renderer.fill_quad(
            Quad {
                bounds,
                border: border::rounded(self.kit.metrics().radius.medium)
                    .width(1)
                    .color(rgb(c.border)),
                ..Default::default()
            },
            rgb(c.panel),
        );
        renderer.fill_paragraph(
            self.label,
            bounds.position() + TIP_PADDING,
            rgb(c.text),
            bounds,
        );
    }
}
