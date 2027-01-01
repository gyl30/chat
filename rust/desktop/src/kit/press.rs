use super::{Face, Kit, Look, Size, Ui};
use crate::Action;
use iced::{
    Color, Element, Event, Length, Padding, Point, Rectangle, Size as Extent, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        layout::{self, Limits},
        mouse, overlay, renderer,
        widget::{
            Id, Operation, Tree,
            operation::Focusable,
            tree::{self, Tag},
        },
    },
    keyboard::{self, key::Named},
    window,
};
use std::time::{Duration, Instant};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// 与 Qt 的 startDragDistance 相同。
const DRAG_DISTANCE: f32 = 10.;

/// 触发时控件所在的位置和指针位置，菜单据此决定从哪里弹出。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub bounds: Rectangle,
    pub cursor: Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Hovered,
    Pressed,
    Disabled,
}

type Handler<'a> = Box<dyn Fn(Spot) -> Action + 'a>;
type Paint<'a> = Box<dyn Fn(Status, bool) -> Face + 'a>;

/// 可点按的区域。支持键盘聚焦、右键和双击，外观由 `Look` 决定。
pub struct Press<'a> {
    content: Ui<'a>,
    id: Option<Id>,
    on_press: Option<Handler<'a>>,
    on_double: Option<Handler<'a>>,
    on_context: Option<Handler<'a>>,
    on_enter: Option<Handler<'a>>,
    on_hover: Option<Box<dyn Fn(Option<Spot>) -> Action + 'a>>,
    on_drag: Option<Handler<'a>>,
    on_drop: Option<Action>,
    on_key: fn(Named) -> Option<Action>,
    after_move: bool,
    width: Length,
    height: Length,
    padding: Padding,
    focusable: bool,
    passive: bool,
    opened: Option<Rectangle>,
    paint: Paint<'a>,
    /// 左侧的方形标记，随整个控件的状态变化。内容要自己留出位置。
    indicator: Option<(f32, Paint<'a>)>,
}

#[derive(Default)]
struct State {
    pressed: Option<Point>,
    moved: bool,
    focused: bool,
    last_click: Option<Instant>,
    hovered: bool,
    shown: Option<(Status, bool)>,
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn focus(&mut self) {
        self.focused = true;
    }
    fn unfocus(&mut self) {
        self.focused = false;
    }
}

pub(crate) fn press<'a>(content: impl Into<Ui<'a>>) -> Press<'a> {
    Press {
        content: content.into(),
        id: None,
        on_press: None,
        on_double: None,
        on_context: None,
        on_enter: None,
        on_hover: None,
        on_drag: None,
        on_drop: None,
        on_key: |_| None,
        after_move: false,
        width: Length::Shrink,
        height: Length::Shrink,
        padding: Padding::ZERO,
        focusable: true,
        passive: false,
        opened: None,
        paint: Box::new(|_, _| Face::default()),
        indicator: None,
    }
}

impl<'a> Press<'a> {
    pub(crate) fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub(crate) fn on_press(self, action: Action) -> Self {
        self.on_press_at(move |_| action.clone())
    }

    pub(crate) fn on_press_maybe(self, action: Option<Action>) -> Self {
        match action {
            Some(action) => self.on_press(action),
            None => self,
        }
    }

    pub(crate) fn on_press_at(mut self, action: impl Fn(Spot) -> Action + 'a) -> Self {
        self.on_press = Some(Box::new(action));
        self
    }

    pub(crate) fn on_double(mut self, action: Action) -> Self {
        self.on_double = Some(Box::new(move |_| action.clone()));
        self
    }

    pub(crate) fn on_context(mut self, action: impl Fn(Spot) -> Action + 'a) -> Self {
        self.on_context = Some(Box::new(action));
        self
    }

    /// 指针进入时带有控件位置，离开时为空。
    pub(crate) fn on_hover(mut self, action: impl Fn(Option<Spot>) -> Action + 'a) -> Self {
        self.on_hover = Some(Box::new(action));
        self
    }

    /// 聚焦后按回车时执行，没有时与点按相同。
    pub(crate) fn on_enter(mut self, action: Action) -> Self {
        self.on_enter = Some(Box::new(move |_| action.clone()));
        self
    }

    /// 按住并移动一段距离后执行一次，之后松开不再算作点按。
    pub(crate) fn on_drag(self, action: Action) -> Self {
        self.on_drag_maybe(Some(action))
    }

    pub(crate) fn on_drag_maybe(mut self, action: Option<Action>) -> Self {
        self.on_drag = action.map(|action| -> Handler<'a> { Box::new(move |_| action.clone()) });
        self
    }

    /// 出现在静止的指针下时不算悬停，等指针移动后才高亮。
    pub(crate) fn hover_after_move(mut self) -> Self {
        self.after_move = true;
        self
    }

    /// 在别处按下、拖到这里松开时执行。
    pub(crate) fn on_drop(mut self, action: Option<Action>) -> Self {
        self.on_drop = action;
        self
    }

    /// 持有焦点时处理的其他按键，例如列表的翻页键。
    pub(crate) fn on_key(mut self, action: fn(Named) -> Option<Action>) -> Self {
        self.on_key = action;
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

    pub(crate) fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.padding = padding.into();
        self
    }

    /// 对应 Qt 的 NoFocus：Tab 不会停在这个控件上。
    pub(crate) fn skip_focus(mut self) -> Self {
        self.focusable = false;
        self
    }

    fn can_focus(&self) -> bool {
        self.focusable && self.on_press.is_some()
    }

    /// 菜单或面板打开期间，它的按钮保持悬停时的样子。`anchor` 是打开时按钮的位置。
    pub(crate) fn opened(mut self, anchor: Option<Rectangle>) -> Self {
        self.opened = anchor;
        self
    }

    /// 自己不处理点按，只反映指针是否停在上面。
    pub(super) fn passive(mut self) -> Self {
        self.passive = true;
        self.focusable = false;
        self
    }

    pub(crate) fn look(self, kit: Kit, look: Look) -> Self {
        self.paint(move |status, focused| kit.face(look, status, focused))
    }

    pub(crate) fn paint(mut self, paint: impl Fn(Status, bool) -> Face + 'a) -> Self {
        self.paint = Box::new(paint);
        self
    }

    /// 悬停时加上单线外框，用来标出拖放的目标。
    pub(crate) fn outline_hovered(mut self, color: Color) -> Self {
        let paint = std::mem::replace(&mut self.paint, Box::new(|_, _| Face::default()));
        self.paint(move |status, focused| {
            let mut face = paint(status, focused);
            if status == Status::Hovered {
                face.border = iced::border::rounded(0).width(1).color(color);
            }
            face
        })
    }

    pub(super) fn indicator(
        mut self,
        side: f32,
        paint: impl Fn(Status, bool) -> Face + 'a,
    ) -> Self {
        self.indicator = Some((side, Box::new(paint)));
        self
    }

    fn status(&self, state: &State, layout: Layout<'_>, cursor: mouse::Cursor) -> Status {
        if self.on_press.is_none() && !self.passive {
            Status::Disabled
        } else if self.opened == Some(layout.bounds()) {
            Status::Hovered
        } else if !cursor.is_over(layout.bounds()) || (self.after_move && !state.moved) {
            Status::Idle
        } else if state.pressed.is_some() {
            Status::Pressed
        } else {
            Status::Hovered
        }
    }
}

impl Widget<Action, iced::Theme, iced::Renderer> for Press<'_> {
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
        // 列表只让当前行参与焦点遍历，切换后旧行收不到 focus 操作的失焦通知。
        if !self.can_focus() {
            tree.state.downcast_mut::<State>().unfocus();
        }
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Extent<Length> {
        Extent::new(self.width, self.height)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &Limits,
    ) -> layout::Node {
        layout::padded(limits, self.width, self.height, self.padding, |limits| {
            self.content
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, limits)
        })
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(self.id.as_ref(), layout.bounds());
        if self.can_focus() {
            let state = tree.state.downcast_mut::<State>();
            operation.focusable(self.id.as_ref(), layout.bounds(), state);
        }
        operation.traverse(&mut |operation| {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout.children().next().unwrap(),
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
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().unwrap(),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let local = cursor.position();
        let offset = local.map_or(Vector::ZERO, super::input::window_offset);
        let spot = Spot {
            bounds: bounds + offset,
            cursor: local.unwrap_or(bounds.center()) + offset,
        };
        if matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_))) {
            state.focused = false;
        }
        state.moved |= matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. }));
        if !shell.is_event_captured() {
            match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                    if self.on_press.is_some() && cursor.is_over(bounds) =>
                {
                    state.pressed = local;
                    shell.capture_event();
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                    if state.pressed.is_none() && cursor.is_over(bounds) =>
                {
                    if let Some(action) = &self.on_drop {
                        shell.publish(action.clone());
                    }
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                    if state.pressed.is_some() =>
                {
                    state.pressed = None;
                    if cursor.is_over(bounds) {
                        let now = Instant::now();
                        let repeated = state
                            .last_click
                            .is_some_and(|at| now.duration_since(at) < DOUBLE_CLICK);
                        state.last_click = Some(now);
                        let handler = match &self.on_double {
                            Some(double) if repeated => Some(double),
                            _ => self.on_press.as_ref(),
                        };
                        if let Some(handler) = handler {
                            shell.publish(handler(spot));
                        }
                    }
                    shell.capture_event();
                }
                Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                    if let (Some(from), Some(at), Some(drag)) =
                        (state.pressed, local, &self.on_drag)
                        && from.distance(at) > DRAG_DISTANCE
                    {
                        state.pressed = None;
                        shell.publish(drag(spot));
                    }
                }
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
                    if cursor.is_over(bounds) =>
                {
                    if let Some(handler) = &self.on_context {
                        shell.publish(handler(spot));
                        shell.capture_event();
                    }
                }
                Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                    if state.focused && self.can_focus() =>
                {
                    let chosen = matches!(
                        key.as_ref(),
                        keyboard::Key::Named(Named::Enter | Named::Space)
                    );
                    let handler = match key.as_ref() {
                        keyboard::Key::Named(Named::ContextMenu) => self.on_context.as_ref(),
                        keyboard::Key::Named(Named::F10) if modifiers.shift() => {
                            self.on_context.as_ref()
                        }
                        keyboard::Key::Named(Named::Enter) if self.on_enter.is_some() => {
                            self.on_enter.as_ref()
                        }
                        _ if chosen => self.on_press.as_ref(),
                        _ => None,
                    };
                    if let Some(handler) = handler {
                        shell.publish(handler(Spot {
                            cursor: Point::new(
                                spot.bounds.center_x(),
                                spot.bounds.y + spot.bounds.height,
                            ),
                            ..spot
                        }));
                        shell.capture_event();
                    } else if let keyboard::Key::Named(key) = key
                        && modifiers.is_empty()
                        && let Some(action) = (self.on_key)(*key)
                    {
                        shell.publish(action);
                        shell.capture_event();
                    }
                }
                _ => {}
            }
        }
        if let Some(handler) = &self.on_hover {
            let hovered = self.on_press.is_some() && cursor.is_over(bounds);
            if state.hovered != hovered {
                state.hovered = hovered;
                shell.publish(handler(hovered.then_some(spot)));
            }
        }
        let status = self.status(state, layout, cursor);
        let shown = Some((status, state.focused));
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            state.shown = shown;
        } else if state.shown.is_some() && state.shown != shown {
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
        let status = self.status(state, layout, cursor);
        let face = (self.paint)(status, state.focused);
        let bounds = layout.bounds();
        face.draw(renderer, bounds);
        if let Some((side, paint)) = &self.indicator {
            let corner = Point::new(
                bounds.x + self.padding.left,
                bounds.y + ((bounds.height - side) / 2.).floor(),
            );
            let mark = Rectangle::new(corner, Extent::new(*side, *side));
            paint(status, state.focused).draw(renderer, mark);
        }
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            &renderer::Style {
                text_color: face.text.unwrap_or(style.text_color),
            },
            layout.children().next().unwrap(),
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
        let inner = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout.children().next().unwrap(),
            cursor,
            viewport,
            renderer,
        );
        if inner == mouse::Interaction::None
            && self.on_press.is_some()
            && cursor.is_over(layout.bounds())
        {
            mouse::Interaction::Pointer
        } else {
            inner
        }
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
            layout.children().next().unwrap(),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<Press<'a>> for Ui<'a> {
    fn from(press: Press<'a>) -> Self {
        Element::new(press)
    }
}

impl Kit {
    /// 文字按钮，高度和左右留白取自 Qt 样式表中对应的按钮。
    pub(crate) fn button<'a>(
        self,
        label: impl iced::widget::text::IntoFragment<'a>,
        look: Look,
    ) -> Press<'a> {
        let label = if self.semibold_look(look) {
            self.semibold(label, Size::Body)
        } else {
            self.text(label, Size::Body)
        };
        let border = self.button_border(look);
        let height = f32::from(self.metrics().control.button) + 2. * border;
        let label = iced::widget::column![
            iced::widget::space::horizontal().width(self.button_width(look)),
            label
        ]
        .align_x(iced::Center);
        press(iced::widget::container(label).center(iced::Fill))
            .height(height)
            .padding([0., self.button_padding(look) + border])
            .look(self, look)
    }

    /// 申请列表里的圆角小按钮，`requestButton`。
    pub(crate) fn pill<'a>(
        self,
        label: &'a str,
        primary: bool,
        action: Option<crate::Action>,
    ) -> Press<'a> {
        let text = if primary {
            self.semibold(label, Size::Meta)
        } else {
            self.text(label, Size::Meta)
        };
        let radius = self.metrics().radius.request_pill;
        let c = self.colors();
        press(iced::widget::container(text).center(iced::Fill))
            .width(78)
            .height(f32::from(self.metrics().control.button))
            .on_press_maybe(action)
            .paint(move |status, focused| {
                let look = if primary { Look::Primary } else { Look::Action };
                let mut face = self.face(look, status, focused);
                face.border.radius = radius.into();
                if !primary {
                    let fill = match status {
                        Status::Hovered | Status::Pressed => c.selected,
                        _ => c.subtle,
                    };
                    face.background = Some(crate::appearance::rgb(fill).into());
                    if !focused {
                        face.border.color = Color::TRANSPARENT;
                    }
                }
                face
            })
    }

    /// 消息列表右下角的跳转按钮。
    pub(crate) fn jump_button<'a>(self, content: impl Into<Ui<'a>>) -> Press<'a> {
        let (height, padding) = self.classic().map_or((36., 9.), |skin| skin.jump);
        press(iced::widget::container(content).center_y(iced::Fill))
            .height(height)
            .padding([0., padding])
            .look(self, Look::Jump)
    }

    /// 只有图标的按钮，`hint` 是悬停提示。
    pub(crate) fn tool<'a>(
        self,
        icon: super::Glyph,
        side: u16,
        icon_side: u16,
        look: Look,
        hint: &'a str,
        action: Option<Action>,
    ) -> Ui<'a> {
        let colors = self.colors();
        let color = match look {
            Look::Compose => colors.toolbar_icon,
            Look::Close | Look::Back => colors.popup_title_icon,
            _ => colors.navigation_icon,
        };
        self.tinted_tool(icon, [side, icon_side], look, color, hint, action)
    }

    /// 弹窗正文里的图标按钮，图标用次要文字的颜色。
    pub(crate) fn quiet_tool<'a>(
        self,
        icon: super::Glyph,
        side: u16,
        hint: &'a str,
        action: Option<Action>,
    ) -> Ui<'a> {
        let sides = [side, self.metrics().icon.action];
        let color = self.colors().text_secondary;
        self.tinted_tool(icon, sides, Look::Navigation, color, hint, action)
    }

    fn tinted_tool<'a>(
        self,
        icon: super::Glyph,
        [side, icon_side]: [u16; 2],
        look: Look,
        color: chat_theme::Rgb,
        hint: &'a str,
        action: Option<Action>,
    ) -> Ui<'a> {
        let color = self.icon_ink(color, action.is_some());
        let icon_side = match self.classic() {
            Some(skin) if matches!(look, Look::Close | Look::Back) => {
                icon_side.min(side - 2 * skin.caps.dialog_margin as u16 - 2)
            }
            _ => icon_side,
        };
        let glyph = self.glyph(icon, icon_side, crate::appearance::rgb(color));
        let button = press(iced::widget::container(glyph).center(f32::from(side)))
            .on_press_maybe(action)
            .look(self, look);
        self.tooltip(button, hint)
    }
}
