use super::{Face, Kit, STANDARD, Ui};
use crate::{Action, appearance::rgb};
use chat_theme::Preference;
use iced::{
    Background, Color, Degrees, Element, Event, Length, Rectangle, Size, Vector,
    advanced::{
        Clipboard, InputMethod, Layout, Renderer as _, Shell, Widget,
        layout::{self, Limits, Node},
        mouse, overlay,
        renderer::{self, Quad},
        widget::{
            Id, Operation, Tree,
            operation::scrollable::{AbsoluteOffset, RelativeOffset, Scrollable},
            tree::{self, Tag},
        },
    },
    border,
    gradient::Linear,
    window,
};
use std::time::{Duration, Instant};

/// Qt 每格滚轮移动三行，每行 24 像素。
const NOTCH: f32 = 72.;
const HANDLE_MIN: f32 = 36.;
const LINGER: Duration = Duration::from_millis(900);

/// 滚动位置：已滚过的距离和离末尾的距离。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub above: f32,
    pub below: f32,
}

type OnScroll<'a> = Box<dyn Fn(Place) -> Action + 'a>;

/// 纵向滚动区。滚轮带缓动，滚动条与 Qt 的样式相同。
pub struct Scroll<'a> {
    kit: Kit,
    content: Ui<'a>,
    id: Option<Id>,
    width: Length,
    height: Length,
    overlay: bool,
    on_scroll: Option<OnScroll<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Offset {
    At(f32),
    Ratio(f32),
}

struct Glide {
    from: f32,
    to: f32,
    started: Instant,
    /// 上一帧设置的位置；与当前位置不同说明有别的操作移动了列表。
    last: f32,
}

struct State {
    offset: Offset,
    glide: Option<Glide>,
    /// 按下滑块时指针离滑块上沿的距离。
    grabbed: Option<f32>,
    hovered: bool,
    /// 浮动滚动条显示到这一刻。
    until: Option<Instant>,
    reported: Option<(Place, f32)>,
    reserved: bool,
}

#[derive(Clone, Copy)]
struct Extent {
    view: Rectangle,
    end: f32,
}

impl Extent {
    fn new(view: Rectangle, content: Rectangle) -> Self {
        Self {
            view,
            end: (content.height - view.height).max(0.).ceil(),
        }
    }

    fn track(self, width: f32) -> Rectangle {
        Rectangle {
            x: self.view.x + self.view.width - width,
            width,
            ..self.view
        }
    }

    fn handle(self, width: f32, offset: f32) -> Rectangle {
        let track = self.track(width);
        let length = (track.height * track.height / (track.height + self.end))
            .max(HANDLE_MIN)
            .min(track.height);
        let travel = track.height - length;
        Rectangle {
            y: track.y + (travel * offset / self.end.max(1.)).round(),
            height: length.round(),
            ..track
        }
    }

    /// 滑块上沿位于 `y` 时对应的滚动位置。
    fn offset_at(self, width: f32, y: f32) -> f32 {
        let travel = self.view.height - self.handle(width, 0.).height;
        ((y - self.view.y) / travel.max(1.) * self.end).clamp(0., self.end)
    }
}

impl State {
    fn new() -> Self {
        Self {
            offset: Offset::At(0.),
            glide: None,
            grabbed: None,
            hovered: false,
            until: None,
            reported: None,
            reserved: false,
        }
    }

    fn y(&self, extent: Extent) -> f32 {
        match self.offset {
            Offset::At(y) => y.clamp(0., extent.end).round(),
            Offset::Ratio(ratio) => (extent.end * ratio).round(),
        }
    }

    fn place(&self, extent: Extent) -> Place {
        let above = self.y(extent);
        Place {
            above,
            below: extent.end - above,
        }
    }

    fn jump(&mut self, y: f32, extent: Extent) {
        self.glide = None;
        self.offset = Offset::At(y.clamp(0., extent.end));
    }

    /// 返回滚轮是否移动了内容；已到尽头时交给外层处理。
    fn wheel(&mut self, delta: f32, eased: bool, extent: Extent, now: Instant) -> bool {
        let current = self.y(extent);
        let base = match &self.glide {
            Some(glide) if glide.last == current => glide.to,
            _ => current,
        };
        let to = (base - delta).clamp(0., extent.end);
        if to == base {
            return false;
        }
        if eased {
            self.offset = Offset::At(current);
            self.glide = Some(Glide {
                from: current,
                to,
                started: now,
                last: current,
            });
        } else {
            self.jump(to, extent);
        }
        true
    }

    /// 推进缓动，返回是否还需要下一帧。
    fn advance(&mut self, extent: Extent, now: Instant) -> bool {
        let current = self.y(extent);
        let Some(glide) = &mut self.glide else {
            return false;
        };
        if glide.last != current {
            self.glide = None;
            return false;
        }
        let elapsed = now.saturating_duration_since(glide.started).as_secs_f32() * 1000.;
        let rest = (1. - elapsed / STANDARD as f32).max(0.);
        let y = glide.to + (glide.from - glide.to) * rest * rest * rest;
        glide.last = y.round().clamp(0., extent.end);
        self.offset = Offset::At(glide.last);
        if rest == 0. {
            self.glide = None;
        }
        self.glide.is_some()
    }
}

impl Scrollable for State {
    fn snap_to(&mut self, offset: RelativeOffset<Option<f32>>) {
        if let Some(y) = offset.y {
            self.glide = None;
            self.offset = Offset::Ratio(y.clamp(0., 1.));
        }
    }

    fn scroll_to(&mut self, offset: AbsoluteOffset<Option<f32>>) {
        if let Some(y) = offset.y {
            self.glide = None;
            self.offset = Offset::At(y.max(0.));
        }
    }

    fn scroll_by(&mut self, offset: AbsoluteOffset, bounds: Rectangle, content: Rectangle) {
        let extent = Extent::new(bounds, content);
        self.jump(self.y(extent) + offset.y, extent);
    }
}

/// 滚动条的样式，对应样式表中的 QScrollBar。
struct Bar {
    width: f32,
    track: Option<Background>,
    edge: Option<Color>,
    handle: Face,
    margin: Vector,
}

impl Kit {
    /// 纵向滚动区。内容超出时滚动条占去右侧的宽度。
    pub(crate) fn scroll<'a>(self, content: impl Into<Ui<'a>>) -> Scroll<'a> {
        Scroll {
            kit: self,
            content: content.into(),
            id: None,
            width: Length::Shrink,
            height: Length::Shrink,
            overlay: false,
            on_scroll: None,
        }
    }

    fn scroll_bar(self, overlay: bool, active: bool) -> Bar {
        let across = |stops: &[(f32, u32)]| -> Background {
            stops
                .iter()
                .fold(Linear::new(Degrees(90.)), |line, &(at, color)| {
                    line.add_stop(at, rgb(chat_theme::Rgb(color)))
                })
                .into()
        };
        let solid = |color| rgb(chat_theme::Rgb(color));
        let handle = |face: Background, line, radius: f32| Face {
            background: Some(face),
            border: border::rounded(radius).width(1).color(line),
            ..Face::default()
        };
        let mut bar = match self.mode {
            Preference::Xp => Bar {
                width: 15.,
                track: Some(solid(0xf7f7f2).into()),
                edge: Some(solid(0xeeede5)),
                handle: handle(
                    across(&[(0., 0xd2defc), (0.5, 0xc1d3fb), (1., 0xadc3f4)]),
                    solid(if active { 0x7e9de3 } else { 0x9ab0e8 }),
                    2.,
                ),
                margin: Vector::new(1., 1.),
            },
            Preference::Aqua => Bar {
                width: 15.,
                track: Some(across(&[(0., 0xc8c8c8), (0.3, 0xe6e6e6), (1., 0xf5f5f5)])),
                edge: Some(solid(0xb5b5b5)),
                handle: handle(
                    across(&[
                        (0., 0xa9cdf6),
                        (0.45, 0x6fa3e6),
                        (0.5, 0x4f8bdc),
                        (1., 0x8dbdf2),
                    ]),
                    solid(0x3f6bb0),
                    6.,
                ),
                margin: Vector::new(1., 1.),
            },
            Preference::Platinum => Bar {
                width: 15.,
                track: Some(solid(0xcccccc).into()),
                edge: Some(solid(0x888888)),
                handle: handle(
                    across(&[(0., 0xddddff), (0.5, 0xaaaadd), (1., 0x8888bb)]),
                    solid(0x333333),
                    0.,
                ),
                margin: Vector::ZERO,
            },
            _ => {
                let radius = &self.metrics().radius;
                let (alpha, corner, side) = if active {
                    (170., radius.small, 0.)
                } else {
                    (110., radius.scroll_handle, 1.)
                };
                Bar {
                    width: 8.,
                    track: None,
                    edge: None,
                    handle: Face {
                        background: Some(Color::from_rgba8(128, 128, 128, alpha / 255.).into()),
                        border: border::rounded(corner),
                        ..Face::default()
                    },
                    margin: Vector::new(side, 2.),
                }
            }
        };
        if overlay {
            bar.width = self.metrics().chat.scroll_overlay_width.into();
        }
        bar
    }
}

impl<'a> Scroll<'a> {
    pub(crate) fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub(crate) fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub(crate) fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }

    /// 滚动条浮在内容上，只在滚动时出现，用于消息列表。
    pub(crate) fn overlay(mut self) -> Self {
        self.overlay = true;
        self
    }

    /// 位置或内容高度变化后触发。
    pub(crate) fn on_scroll(mut self, action: impl Fn(Place) -> Action + 'a) -> Self {
        self.on_scroll = Some(Box::new(action));
        self
    }

    fn bar_width(&self) -> f32 {
        self.kit.scroll_bar(self.overlay, false).width
    }

    fn bar_visible(&self, state: &State, extent: Extent) -> bool {
        extent.end > 0. && (!self.overlay || state.grabbed.is_some() || state.until.is_some())
    }

    /// 返回事件是否由滚动条处理。
    fn update_bar(
        &self,
        state: &mut State,
        event: &Event,
        extent: Extent,
        cursor: mouse::Cursor,
    ) -> bool {
        let width = self.bar_width();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if state.hovered => {
                let Some(at) = cursor.position() else {
                    return false;
                };
                let offset = state.y(extent);
                let handle = extent.handle(width, offset);
                if at.y < handle.y {
                    state.jump(offset - extent.view.height, extent);
                } else if at.y > handle.y + handle.height {
                    state.jump(offset + extent.view.height, extent);
                } else {
                    state.grabbed = Some(at.y - handle.y);
                }
                true
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let (Some(grip), Some(at)) = (state.grabbed, cursor.land().position()) {
                    state.jump(extent.offset_at(width, at.y - grip), extent);
                }
                state.grabbed.is_some()
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let released = state.grabbed.take().is_some();
                if released {
                    state.until = Some(Instant::now() + LINGER);
                }
                released
            }
            _ => false,
        }
    }

    /// 每一帧推进缓动、收起浮动滚动条，并报告位置变化。
    fn frame(
        &self,
        state: &mut State,
        extent: Extent,
        now: Instant,
        shell: &mut Shell<'_, Action>,
    ) {
        if state.advance(extent, now) {
            shell.request_redraw();
        }
        let place = state.place(extent);
        let shown = (place, extent.view.height);
        if state.reported != Some(shown) {
            let moved = state
                .reported
                .is_some_and(|(before, _)| before.above != place.above);
            state.reported = Some(shown);
            if moved {
                state.until = Some(now + LINGER);
            }
            if let Some(on_scroll) = &self.on_scroll {
                shell.publish(on_scroll(place));
            }
        }
        match state.until {
            Some(until) if until <= now => state.until = None,
            Some(until) if self.overlay => shell.request_redraw_at(until),
            _ => {}
        }
    }
}

impl Widget<Action, iced::Theme, iced::Renderer> for Scroll<'_> {
    fn tag(&self) -> Tag {
        Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::new())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &Limits) -> Node {
        let bar = self.bar_width();
        let (width, height) = (self.width, self.height);
        let content = &mut self.content;
        let child = &mut tree.children[0];
        let mut place = |reserved: bool| {
            let padding = iced::Padding::ZERO.right(if reserved { bar } else { 0. });
            layout::padded(limits, width, height, padding, |limits| {
                let limits = Limits::with_compression(
                    limits.min(),
                    Size::new(limits.max().width, f32::INFINITY),
                    Size::new(false, true),
                );
                content.as_widget_mut().layout(child, renderer, &limits)
            })
        };
        if self.overlay {
            return place(false);
        }
        let state = tree.state.downcast_mut::<State>();
        let node = place(state.reserved);
        let overflows = node.children()[0].size().height > node.size().height;
        if overflows == state.reserved {
            return node;
        }
        state.reserved = overflows;
        place(overflows)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let content = layout.children().next().unwrap();
        let translation = Vector::new(0., state.y(Extent::new(layout.bounds(), content.bounds())));
        operation.scrollable(
            self.id.as_ref(),
            layout.bounds(),
            content.bounds(),
            translation,
            state,
        );
        operation.traverse(&mut |operation| {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                content,
                renderer,
                operation,
            );
        });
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
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let view = layout.bounds();
        let content = layout.children().next().unwrap();
        let extent = Extent::new(view, content.bounds());
        let before = state.y(extent);
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            self.frame(state, extent, *now, shell);
        }
        let hovered =
            self.bar_visible(state, extent) && cursor.is_over(extent.track(self.bar_width()));
        if hovered != state.hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }
        if self.update_bar(state, event, extent, cursor) {
            shell.request_redraw();
            shell.capture_event();
            return;
        }
        let shift = Vector::new(0., state.y(extent));
        let inner = if cursor.is_over(view) && !hovered {
            cursor + shift
        } else {
            cursor.levitate() + shift
        };
        let had_input_method = shell.input_method().is_enabled();
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            content,
            inner,
            renderer,
            clipboard,
            shell,
            &(view + shift),
        );
        if !had_input_method && let InputMethod::Enabled { cursor, .. } = shell.input_method_mut() {
            *cursor = *cursor - shift;
        }
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::WheelScrolled { delta }) = event
            && cursor.is_over(view)
        {
            let (delta, eased) = match *delta {
                mouse::ScrollDelta::Lines { y, .. } => (y * NOTCH, !self.kit.still),
                mouse::ScrollDelta::Pixels { y, .. } => (y, false),
            };
            if state.wheel(delta, eased, extent, Instant::now()) {
                shell.capture_event();
                shell.request_redraw();
            }
        }
        if state.y(extent) != before {
            shell.request_redraw();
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
        let view = layout.bounds();
        let Some(visible) = view.intersection(viewport) else {
            return;
        };
        let content = layout.children().next().unwrap();
        let extent = Extent::new(view, content.bounds());
        let shift = Vector::new(0., state.y(extent));
        let inner = if cursor.is_over(view) && !state.hovered && state.grabbed.is_none() {
            cursor + shift
        } else {
            mouse::Cursor::Unavailable
        };
        renderer.with_layer(visible, |renderer| {
            renderer.with_translation(-shift, |renderer| {
                self.content.as_widget().draw(
                    &tree.children[0],
                    renderer,
                    theme,
                    style,
                    content,
                    inner,
                    &(visible + shift),
                );
            });
        });
        if !self.bar_visible(state, extent) {
            return;
        }
        let bar = self
            .kit
            .scroll_bar(self.overlay, state.hovered || state.grabbed.is_some());
        let track = extent.track(bar.width);
        let edge = if bar.edge.is_some() { 1. } else { 0. };
        renderer.with_layer(visible, |renderer| {
            let mut fill = |bounds, border, background: Background| {
                renderer.fill_quad(
                    Quad {
                        bounds,
                        border,
                        ..Quad::default()
                    },
                    background,
                );
            };
            if let Some(background) = bar.track {
                fill(track, border::rounded(0), background);
            }
            if let Some(color) = bar.edge {
                fill(
                    Rectangle { width: 1., ..track },
                    border::rounded(0),
                    color.into(),
                );
            }
            let handle = extent.handle(bar.width, shift.y);
            let handle = Rectangle {
                x: handle.x + edge + bar.margin.x,
                y: handle.y + bar.margin.y,
                width: handle.width - edge - 2. * bar.margin.x,
                height: handle.height - 2. * bar.margin.y,
            };
            if let Some(background) = bar.handle.background {
                fill(handle, bar.handle.border, background);
            }
        });
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        let view = layout.bounds();
        if state.grabbed.is_some() || (state.hovered && cursor.is_over(view)) {
            return mouse::Interaction::Idle;
        }
        let content = layout.children().next().unwrap();
        let shift = Vector::new(0., state.y(Extent::new(view, content.bounds())));
        let inner = if cursor.is_over(view) {
            cursor + shift
        } else {
            cursor.levitate() + shift
        };
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            content,
            inner,
            &(view + shift),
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
        let state = tree.state.downcast_ref::<State>();
        let view = layout.bounds();
        let content = layout.children().next().unwrap();
        let shift = Vector::new(0., state.y(Extent::new(view, content.bounds())));
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            content,
            renderer,
            &view.intersection(viewport).unwrap_or(*viewport),
            translation - shift,
        )
    }
}

impl<'a> From<Scroll<'a>> for Ui<'a> {
    fn from(scroll: Scroll<'a>) -> Self {
        Element::new(scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extent() -> Extent {
        let view = Rectangle::new(iced::Point::new(0., 100.), Size::new(300., 400.));
        Extent::new(view, Rectangle::with_size(Size::new(300., 2000.)))
    }

    #[test]
    fn wheel_steps_add_up_while_gliding_and_stop_at_the_ends() {
        let (extent, start) = (extent(), Instant::now());
        let mut state = State::new();
        assert!(!state.wheel(NOTCH, true, extent, start), "已在开头");
        assert!(state.wheel(-NOTCH, true, extent, start));
        let half = start + Duration::from_millis(60);
        assert!(state.advance(extent, half));
        let y = state.y(extent);
        assert!(y > NOTCH / 2. && y < NOTCH, "先快后慢：{y}");
        assert!(state.wheel(-NOTCH, true, extent, half));
        assert!(!state.advance(extent, half + Duration::from_millis(STANDARD)));
        assert_eq!(state.y(extent), 2. * NOTCH);
        assert!(state.wheel(-1e6, false, extent, half));
        assert_eq!(state.place(extent).below, 0.);
        assert!(!state.wheel(-NOTCH, true, extent, half), "已在末尾");
    }

    #[test]
    fn another_movement_cancels_the_glide() {
        let (extent, start) = (extent(), Instant::now());
        let mut state = State::new();
        state.wheel(-NOTCH, true, extent, start);
        state.scroll_to(AbsoluteOffset {
            x: None,
            y: Some(900.),
        });
        assert!(!state.advance(extent, start + Duration::from_millis(90)));
        assert_eq!(state.y(extent), 900.);
    }

    #[test]
    fn dragging_the_handle_covers_the_whole_content() {
        let extent = extent();
        assert_eq!(extent.handle(8., 0.).y, 100.);
        let last = extent.handle(8., extent.end);
        assert_eq!(last.y + last.height, 500.);
        assert_eq!(extent.offset_at(8., last.y), extent.end);
        assert_eq!(extent.offset_at(8., 0.), 0.);
    }

    #[test]
    fn a_list_at_its_end_follows_new_content() {
        let mut state = State::new();
        state.snap_to(RelativeOffset {
            x: None,
            y: Some(1.),
        });
        let grown = Extent {
            end: 5000.,
            ..extent()
        };
        assert_eq!(state.y(grown), 5000.);
    }
}
