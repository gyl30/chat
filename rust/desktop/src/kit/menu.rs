use super::{Glyph, Kit, Size, Spot, Ui, icon, press, shade::Shade, skin::color};
use crate::chat::AttachAction;
use crate::{Action, App, appearance::rgb};
use iced::{
    Center, Color, Fill, Point, Rectangle, Task, border,
    widget::{column, container, mouse_area, opaque, pin, responsive, row, space, stack, svg},
};

const CLOSE_DELAY: std::time::Duration = std::time::Duration::from_millis(150);
const GLYPH: u16 = 22;
const PORTRAIT: u16 = 24;
/// Qt 在带子菜单的行末画的实心三角。
const ARROW: &[u8] =
    b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 8'><path d='M0 0L4 4L0 8Z'/></svg>";

/// 菜单各部分的尺寸。图标列只在有图标的菜单里出现。
#[derive(Clone, Copy)]
struct Shape {
    outer: f32,
    inset: f32,
    line: f32,
    padding: f32,
    separator: f32,
    separator_inset: f32,
    text_left: f32,
    text_right: f32,
    /// 下拉列表的当前项。
    current: Option<usize>,
}

impl Shape {
    fn row(&self, entry: &Entry) -> f32 {
        if matches!(entry.kind, Kind::Separator) {
            self.separator
        } else if entry.portrait {
            self.line.max(PORTRAIT.into()) + self.padding
        } else if entry.icon.is_some() {
            self.line.max(GLYPH.into()) + self.padding
        } else {
            self.line + self.padding
        }
    }

    /// 前 `count` 行之前和之间的高度，也就是下一行的顶部。
    fn top(&self, entries: &[Entry], count: usize) -> f32 {
        self.outer
            + entries[..count]
                .iter()
                .map(|entry| self.row(entry))
                .sum::<f32>()
    }

    fn height(&self, entries: &[Entry]) -> f32 {
        self.top(entries, entries.len()) + self.outer
    }
}

#[derive(Clone, Debug)]
enum Kind {
    Choose(Option<Box<Action>>),
    Open(Vec<Entry>),
    Separator,
}

/// 菜单中的一行。没有动作的行显示为禁用。
#[derive(Clone, Debug)]
pub struct Entry {
    icon: Option<Glyph>,
    /// 用文字的首字头像作图标。
    portrait: bool,
    label: String,
    danger: bool,
    strong: bool,
    kind: Kind,
}

impl Entry {
    #[cfg(test)]
    pub(crate) fn label(&self) -> &str {
        &self.label
    }

    /// 最近账号一类的菜单项，图标是名称的首字头像。
    pub(crate) fn portrait(mut self) -> Self {
        self.portrait = true;
        self
    }

    /// 图标与文字同色。
    pub(crate) fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    pub(crate) fn new(icon: Glyph, label: impl Into<String>, action: Action) -> Self {
        Self::plain(label, action).icon(icon)
    }

    pub(crate) fn plain(label: impl Into<String>, action: Action) -> Self {
        Self {
            icon: None,
            portrait: false,
            label: label.into(),
            danger: false,
            strong: false,
            kind: Kind::Choose(Some(Box::new(action))),
        }
    }

    pub(crate) fn submenu(label: impl Into<String>, entries: Vec<Entry>) -> Self {
        Self {
            icon: None,
            portrait: false,
            label: label.into(),
            danger: false,
            strong: false,
            kind: Kind::Open(entries),
        }
    }

    pub(crate) fn separator() -> Self {
        Self {
            icon: None,
            portrait: false,
            label: String::new(),
            danger: false,
            strong: false,
            kind: Kind::Separator,
        }
    }

    pub(crate) fn icon(mut self, icon: Glyph) -> Self {
        self.icon = Some(icon);
        self
    }

    pub(crate) fn checked(self, on: bool) -> Self {
        if on { self.icon(icon!("check")) } else { self }
    }

    pub(crate) fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub(crate) fn enabled(mut self, enabled: bool) -> Self {
        if !enabled && let Kind::Choose(action) = &mut self.kind {
            *action = None;
        }
        self
    }

    fn selectable(&self) -> bool {
        match &self.kind {
            Kind::Choose(action) => action.is_some(),
            Kind::Open(entries) => !entries.is_empty(),
            Kind::Separator => false,
        }
    }
}

/// 弹出菜单的内容、位置和当前高亮。
#[derive(Clone, Debug)]
pub struct Popup {
    anchor: Rectangle,
    entries: Vec<Entry>,
    /// 逐层展开的子菜单，每一项是它在上一层中的序号。
    path: Vec<usize>,
    /// 最里层菜单中的高亮。
    focus: Option<usize>,
    style: Style,
    /// 悬停打开的菜单在指针离开后自动关闭。
    trail: Option<Trail>,
}

/// 指针是否还在打开菜单的按钮或菜单上，`turn` 用来作废之前的等待。
#[derive(Clone, Copy, Debug, Default)]
struct Trail {
    turn: u64,
    leaving: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    /// 带图标列的菜单。
    Menu,
    /// 覆盖在下拉框上的选项列表，宽度与下拉框相同，当前项与下拉框重合。
    Combo { current: usize },
    /// 右边与按钮右边对齐的菜单。
    Right,
    /// 与上方控件等宽的菜单。
    Wide,
}

#[derive(Clone, Debug)]
pub enum PopupEvent {
    Open(Popup),
    /// 菜单层级和其中的行。
    Hover(usize, usize),
    Choose(usize, usize),
    /// 指针移到菜单以外的位置，只有悬停打开的菜单会收到。
    Moved(Point),
    Expire(u64),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
}

impl Popup {
    /// 在指针处弹出，用于右键菜单。
    pub(crate) fn at_cursor(spot: Spot, entries: Vec<Entry>) -> Action {
        Self::at(
            Rectangle::new(spot.cursor, iced::Size::ZERO),
            entries,
            Style::Menu,
        )
    }

    /// 在按钮下方弹出；下方放不下时改到上方。
    pub(crate) fn below(spot: Spot, entries: Vec<Entry>) -> Action {
        Self::at(spot.bounds, entries, Style::Menu)
    }

    /// 在按钮下方弹出，右边与按钮对齐。
    pub(crate) fn below_right(spot: Spot, entries: Vec<Entry>) -> Action {
        Self::at(spot.bounds, entries, Style::Right)
    }

    pub(super) fn anchor(&self) -> Rectangle {
        self.anchor
    }

    /// 由悬停打开，指针离开按钮和菜单后关闭。
    pub(crate) fn hovering(spot: Spot, entries: Vec<Entry>) -> Action {
        let mut popup = Self::new(spot.bounds, entries, Style::Menu);
        popup.trail = Some(Trail::default());
        Action::Popup(PopupEvent::Open(popup))
    }

    /// 在输入框下方弹出，与输入框等宽。
    pub(crate) fn wide(spot: Spot, entries: Vec<Entry>) -> Action {
        Self::at(spot.bounds, entries, Style::Wide)
    }

    pub(crate) fn combo(spot: Spot, entries: Vec<Entry>, current: usize) -> Action {
        Self::at(spot.bounds, entries, Style::Combo { current })
    }

    fn at(anchor: Rectangle, entries: Vec<Entry>, style: Style) -> Action {
        Action::Popup(PopupEvent::Open(Self::new(anchor, entries, style)))
    }

    fn new(anchor: Rectangle, entries: Vec<Entry>, style: Style) -> Self {
        Self {
            anchor,
            entries,
            focus: match style {
                Style::Combo { current } => Some(current),
                _ => None,
            },
            path: Vec::new(),
            style,
            trail: None,
        }
    }

    /// 指针离开时返回需要等待的编号，回到按钮或菜单上时取消等待。
    fn track(&mut self, inside: bool) -> Option<u64> {
        let trail = self.trail.as_mut()?;
        if trail.leaving != inside {
            return None;
        }
        trail.leaving = !inside;
        trail.turn += 1;
        trail.leaving.then_some(trail.turn)
    }

    #[cfg(test)]
    pub(crate) fn labels(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.label.as_str())
    }

    /// 菜单打开期间替换内容，例如收藏状态查询返回之后。
    pub(crate) fn replace(&mut self, entries: Vec<Entry>) {
        if entries.len() != self.entries.len() {
            self.path.clear();
            self.focus = None;
        }
        self.entries = entries;
        while self.level(self.path.len()).is_none() {
            self.path.pop();
            self.focus = None;
        }
    }

    fn level(&self, depth: usize) -> Option<&[Entry]> {
        let mut entries = self.entries.as_slice();
        for &index in self.path.get(..depth)? {
            entries = match &entries.get(index)?.kind {
                Kind::Open(inner) => inner,
                _ => return None,
            };
        }
        Some(entries)
    }

    fn innermost(&self) -> &[Entry] {
        self.level(self.path.len()).unwrap_or_default()
    }

    fn highlight(&self, depth: usize) -> Option<usize> {
        self.path.get(depth).copied().or(self.focus)
    }

    fn hover(&mut self, depth: usize, index: usize) {
        if self.path.get(depth) == Some(&index) {
            self.path.truncate(depth + 1);
            self.focus = None;
            return;
        }
        self.path.truncate(depth);
        self.focus = Some(index);
        if matches!(self.innermost().get(index), Some(Entry { kind: Kind::Open(e), .. }) if !e.is_empty())
        {
            self.path.push(index);
            self.focus = None;
        }
    }

    /// 返回被选中的动作；选中带子菜单的行只会展开它。
    fn choose(&mut self, depth: usize, index: usize) -> Option<Action> {
        match &self.level(depth)?.get(index)?.kind {
            Kind::Choose(action) => action.as_deref().cloned(),
            Kind::Open(_) => {
                self.hover(depth, index);
                None
            }
            Kind::Separator => None,
        }
    }

    /// Esc 先收起最里层的子菜单，返回是否收起了一层。
    pub(crate) fn leave(&mut self) -> bool {
        let parent = self.path.pop();
        if parent.is_some() {
            self.focus = parent;
        }
        parent.is_some()
    }

    fn key(&mut self, key: Key) -> Option<Action> {
        match key {
            Key::Up | Key::Down => {
                if self.focus.is_none() {
                    self.focus = self.path.pop();
                }
                self.focus = step(self.innermost(), self.focus, key == Key::Down);
            }
            Key::Left => {
                self.leave();
            }
            Key::Right | Key::Enter => {
                let Some(focus) = self.focus else {
                    self.focus = step(self.innermost(), None, true);
                    return None;
                };
                if matches!(self.innermost().get(focus)?.kind, Kind::Open(_)) {
                    self.path.push(focus);
                    self.focus = step(self.innermost(), None, true);
                } else if key == Key::Enter {
                    return self.choose(self.path.len(), focus);
                }
            }
        }
        None
    }
}

fn step(entries: &[Entry], from: Option<usize>, down: bool) -> Option<usize> {
    let count = entries.len();
    let start = from.unwrap_or(if down { count - 1 } else { 0 });
    (1..=count)
        .map(|offset| {
            if down {
                (start + offset) % count
            } else {
                (start + count - offset) % count
            }
        })
        .find(|&index| entries[index].selectable())
}

/// 菜单左上角：优先在锚点下方，超出窗口时翻到上方，再收进窗口内。
fn place(anchor: Rectangle, menu: iced::Size, window: iced::Size) -> Point {
    let below = anchor.y + anchor.height;
    let y = if below + menu.height <= window.height {
        below
    } else {
        anchor.y - menu.height
    };
    Point::new(
        anchor.x.min(window.width - menu.width).max(0.),
        y.min(window.height - menu.height).max(0.),
    )
}

/// 子菜单紧贴父菜单右侧，放不下时改到左侧。
fn place_nested(
    parent: Rectangle,
    top: f32,
    overlap: f32,
    menu: iced::Size,
    window: iced::Size,
) -> Point {
    let right = parent.x + parent.width - overlap.min(2.);
    let x = if right + menu.width <= window.width {
        right
    } else {
        parent.x - menu.width + overlap.min(2.)
    };
    Point::new(
        x.max(0.),
        (top - overlap).min(window.height - menu.height).max(0.),
    )
}

impl Kit {
    fn menu_shape(self, entries: &[Entry], style: Style) -> Shape {
        let line = self.line(Size::Body);
        let icons = entries
            .iter()
            .any(|entry| entry.icon.is_some() || entry.portrait);
        let skin = self.classic();
        if let Style::Combo { current } = style {
            let outer = if skin.is_some() { 1. } else { 0. };
            return Shape {
                outer,
                inset: outer,
                line,
                padding: 8.,
                separator: 0.,
                separator_inset: 0.,
                text_left: outer + 7.,
                text_right: outer + 7.,
                current: Some(current),
            };
        }
        let (left, right) = if icons { (26., 4.) } else { (0., 0.) };
        match skin {
            Some(skin) => {
                let menu = &skin.menu;
                Shape {
                    outer: menu.outer,
                    inset: menu.inset,
                    line,
                    padding: menu.row,
                    separator: menu.separator.0,
                    separator_inset: menu.inset,
                    text_left: menu.inset + 20. + left,
                    text_right: menu.inset + 24. + right,
                    current: None,
                }
            }
            None => Shape {
                outer: 6.,
                inset: 6.,
                line,
                padding: 14.,
                separator: 11.,
                separator_inset: 14.,
                text_left: 22. + left,
                text_right: 30. + right,
                current: None,
            },
        }
    }

    fn menu_size(self, shape: &Shape, entries: &[Entry]) -> iced::Size {
        let font = self.regular_font();
        let text = entries
            .iter()
            .map(|entry| self.width(&entry.label, Size::Body, font))
            .fold(0., f32::max);
        iced::Size::new(
            shape.text_left + text.ceil() + shape.text_right,
            shape.height(entries),
        )
    }

    /// 高亮行的底色、边框和文字颜色。
    fn lit_row(self, combo: bool) -> super::Face {
        let c = self.colors();
        let flat = |fill: Color, text: Color| super::Face {
            background: Some(fill.into()),
            text: Some(text),
            ..super::Face::default()
        };
        match self.classic() {
            Some(skin) if combo && skin.combo.list_filled => flat(rgb(c.accent), Color::WHITE),
            _ if combo => super::Face {
                border: border::width(1).color(color(0xa0a0a0)),
                ..super::Face::default()
            },
            Some(skin) => super::Face {
                background: skin.menu.selected.background(),
                text: Some(Color::WHITE),
                ..super::Face::default()
            },
            None => super::Face {
                border: border::rounded(self.metrics().radius.small),
                ..flat(rgb(c.selected), rgb(c.text))
            },
        }
    }

    fn menu_panel<'a>(
        self,
        entries: &'a [Entry],
        shape: Shape,
        size: iced::Size,
        focus: Option<usize>,
        depth: usize,
    ) -> Ui<'a> {
        let c = self.colors();
        let radius = &self.metrics().radius;
        let skin = self.classic();
        let combo = shape.current.is_some();
        let separator = skin.map_or(rgb(c.border), |skin| color(skin.menu.separator.1));
        let lit_face = self.lit_row(combo);
        let rows = entries.iter().enumerate().map(|(index, entry)| {
            if matches!(entry.kind, Kind::Separator) {
                let line = container(space::horizontal().height(1))
                    .width(Fill)
                    .style(move |_| container::background(separator));
                return container(line)
                    .padding([(shape.separator - 1.) / 2., shape.separator_inset])
                    .into();
            }
            let enabled = entry.selectable();
            let ink = if !enabled {
                c.text_muted
            } else if entry.danger {
                c.danger
            } else if entry.strong {
                c.text
            } else {
                c.text_secondary
            };
            let lit = enabled && focus == Some(index);
            let text = if !enabled {
                rgb(c.text_muted)
            } else if lit && let Some(text) = lit_face.text {
                text
            } else {
                rgb(c.text)
            };
            // Qt 在填充高亮的下拉列表里给对勾留出位置，文字随之右移。
            let ticked = lit && combo && lit_face.background.is_some();
            let glyph: Option<Ui<'_>> = match entry.icon {
                _ if entry.portrait => Some(self.initial(&entry.label, None, PORTRAIT, None)),
                Some(icon) => Some(self.glyph(icon, GLYPH, rgb(ink)).into()),
                None if ticked && shape.current == Some(index) => {
                    Some(self.glyph(icon!("check"), 16, text).into())
                }
                None => None,
            };
            let column = shape.text_left - shape.inset + if ticked { 26. } else { 0. };
            let mut line = row![
                container(glyph.unwrap_or_else(|| space::horizontal().into()))
                    .padding(iced::Padding::ZERO.left(if ticked { 6. } else { 0. }))
                    .width(column),
                self.text(entry.label.as_str(), Size::Body).color(text),
                space::horizontal()
            ]
            .height(Fill)
            .align_y(Center);
            if matches!(entry.kind, Kind::Open(_)) {
                let arrow = svg(svg::Handle::from_memory(ARROW))
                    .width(4)
                    .height(8)
                    .style(move |_, _| svg::Style {
                        color: Some(rgb(c.text_secondary)),
                    });
                line = line.push(arrow).push(space::horizontal().width(10));
            }
            let item = press(line)
                .width(Fill)
                .height(shape.row(entry))
                .skip_focus()
                .on_press_maybe(enabled.then_some(Action::Popup(PopupEvent::Choose(depth, index))))
                .paint(move |_, _| {
                    if lit {
                        lit_face
                    } else {
                        super::Face::default()
                    }
                });
            container(mouse_area(item).on_enter(Action::Popup(PopupEvent::Hover(depth, index))))
                .padding([0., shape.inset])
                .into()
        });
        let fill = match skin {
            Some(_) => Color::WHITE,
            None if combo => rgb(c.surface),
            None => rgb(c.panel),
        };
        let edge = match skin {
            Some(skin) if combo => border::rounded(radius.popup)
                .width(1)
                .color(color(skin.combo.list_edge)),
            Some(skin) => border::rounded(radius.menu)
                .width(1)
                .color(color(skin.menu.edge)),
            None => border::rounded(radius.menu),
        };
        let shade = Shade {
            color: rgb(c.shadow).scale_alpha(self.skin.opacity.window_shadow),
            offset: self.metrics().popup.menu_shadow_offset.into(),
            // 与 QGraphicsDropShadowEffect 实际画出的衰减最接近的宽度。
            blur: f32::from(self.metrics().popup.menu_shadow_blur) * 0.4,
            radius: radius.menu.into(),
        };
        let rows = column(rows).padding([shape.outer, 0.]);
        let rows: Ui<'_> = if self.menu_size(&shape, entries).height > size.height {
            self.scroll(rows).overlay().into()
        } else {
            rows.into()
        };
        let panel = container(rows)
            .width(size.width)
            .height(size.height)
            .style(move |_| container::background(fill).border(edge));
        #[cfg(target_os = "linux")]
        if !chat_ui_media::desktop::menu_shadows() {
            return opaque(panel);
        }
        opaque(shade.behind(panel))
    }
}

impl App {
    pub(crate) fn popup_update(&mut self, event: PopupEvent) -> Task<Action> {
        let chosen = match event {
            PopupEvent::Open(popup) => {
                self.popup = Some(popup);
                None
            }
            PopupEvent::Close => {
                self.popup = None;
                None
            }
            PopupEvent::Hover(depth, index) => {
                if let Some(popup) = &mut self.popup {
                    popup.hover(depth, index);
                    if popup.trail.is_some() {
                        popup.track(true);
                        return self.attach_update(AttachAction::Left);
                    }
                }
                None
            }
            PopupEvent::Moved(at) => {
                let Some(popup) = &mut self.popup else {
                    return Task::none();
                };
                let inside = popup.anchor.contains(at);
                let waiting = popup.track(inside);
                if !inside {
                    let _ = self.attach_update(AttachAction::Left);
                }
                return match waiting {
                    Some(turn) => {
                        Task::perform(async { tokio::time::sleep(CLOSE_DELAY).await }, move |()| {
                            Action::Popup(PopupEvent::Expire(turn))
                        })
                    }
                    None => Task::none(),
                };
            }
            PopupEvent::Expire(turn) => {
                let expired = |trail: Trail| trail.leaving && trail.turn == turn;
                if self
                    .popup
                    .as_ref()
                    .is_some_and(|p| p.trail.is_some_and(expired))
                {
                    self.popup = None;
                }
                None
            }
            PopupEvent::Choose(depth, index) => self
                .popup
                .as_mut()
                .and_then(|popup| popup.choose(depth, index)),
        };
        self.run_choice(chosen)
    }

    /// 菜单打开时接管方向键和回车。
    pub(crate) fn popup_key(&mut self, key: Key) -> Task<Action> {
        let chosen = self.popup.as_mut().and_then(|popup| popup.key(key));
        self.run_choice(chosen)
    }

    fn run_choice(&mut self, chosen: Option<Action>) -> Task<Action> {
        match chosen {
            Some(action) => {
                self.popup = None;
                self.update(action)
            }
            None => Task::none(),
        }
    }

    pub(crate) fn popup_layer(&self) -> Option<Ui<'_>> {
        let popup = self.popup.as_ref()?;
        let kit = self.kit();
        let close = Action::Popup(PopupEvent::Close);
        let layer = responsive(move |window| {
            let shape = kit.menu_shape(&popup.entries, popup.style);
            let mut size = kit.menu_size(&shape, &popup.entries);
            size.height = size.height.min(window.height);
            let mut anchor = popup.anchor;
            match popup.style {
                Style::Menu => {}
                Style::Right => anchor.x += anchor.width - size.width,
                Style::Wide => size.width = anchor.width,
                Style::Combo { current } => {
                    size.width = anchor.width.max(size.width);
                    let above = (shape.top(&popup.entries, current)
                        + shape.top(&popup.entries, current + 1))
                        / 2.;
                    anchor.y += anchor.height / 2. - above;
                    anchor.height = 0.;
                }
            }
            let at = place(anchor, size, window);
            // 软件渲染不把阴影计入重画范围。菜单大小变化时让整个窗口重画，以免留下旧阴影。
            let repaint = border::rounded(size.width + size.height);
            let backdrop = container(space::horizontal())
                .width(Fill)
                .height(Fill)
                .style(move |_| container::background(iced::Color::TRANSPARENT).border(repaint));
            let backdrop = mouse_area(backdrop)
                .on_press(close.clone())
                .on_right_press(close.clone());
            let mut layers = stack![
                opaque(if popup.trail.is_some() {
                    backdrop.on_move(|at| Action::Popup(PopupEvent::Moved(at)))
                } else {
                    backdrop
                }),
                pin(kit.menu_panel(&popup.entries, shape, size, popup.highlight(0), 0))
                    .position(at)
            ];
            let mut parent = Rectangle::new(at, size);
            let mut shape = shape;
            for (depth, &index) in popup.path.iter().enumerate() {
                let (Some(outer), Some(entries)) = (popup.level(depth), popup.level(depth + 1))
                else {
                    break;
                };
                let top = parent.y + shape.top(outer, index);
                shape = kit.menu_shape(entries, Style::Menu);
                let size = kit.menu_size(&shape, entries);
                let at = place_nested(parent, top, shape.outer, size, window);
                let focus = popup.highlight(depth + 1);
                let panel = kit.menu_panel(entries, shape, size, focus, depth + 1);
                layers = layers.push(pin(panel).position(at));
                parent = Rectangle::new(at, size);
            }
            layers.into()
        });
        Some(super::capture_keys(layer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn popup(entries: Vec<Entry>) -> Popup {
        let action = Popup::at_cursor(
            Spot {
                bounds: Rectangle::default(),
                cursor: Point::ORIGIN,
            },
            entries,
        );
        match action {
            Action::Popup(PopupEvent::Open(popup)) => popup,
            _ => unreachable!(),
        }
    }

    #[test]
    fn keys_skip_separators_and_disabled_rows_and_enter_submenus() {
        let mut menu = popup(vec![
            Entry::plain("一", Action::Tick),
            Entry::separator(),
            Entry::plain("二", Action::Tick).enabled(false),
            Entry::submenu("三", vec![Entry::plain("内", Action::Send)]),
        ]);
        menu.key(Key::Down);
        assert_eq!(menu.focus, Some(0));
        menu.key(Key::Down);
        assert_eq!(menu.focus, Some(3));
        menu.key(Key::Down);
        assert_eq!(menu.focus, Some(0));
        menu.key(Key::Up);
        assert!(menu.key(Key::Enter).is_none());
        assert_eq!((menu.path.as_slice(), menu.focus), (&[3][..], Some(0)));
        assert!(matches!(menu.key(Key::Enter), Some(Action::Send)));
        menu.key(Key::Left);
        assert_eq!((menu.path.len(), menu.focus), (0, Some(3)));
    }

    #[test]
    fn submenus_open_at_any_depth() {
        let inner = Entry::submenu("二", vec![Entry::plain("三", Action::Send)]);
        let mut menu = popup(vec![
            Entry::submenu("一", vec![inner]),
            Entry::plain("四", Action::Tick),
        ]);
        menu.hover(0, 0);
        menu.hover(1, 0);
        menu.hover(2, 0);
        assert_eq!(menu.path, [0, 0]);
        assert!(matches!(menu.choose(2, 0), Some(Action::Send)));
        menu.hover(1, 0);
        assert_eq!((menu.path.as_slice(), menu.focus), (&[0, 0][..], None));
        menu.hover(0, 1);
        assert_eq!((menu.path.len(), menu.focus), (0, Some(1)));
    }

    #[test]
    fn menus_stay_inside_the_window() {
        let window = iced::Size::new(400., 300.);
        let menu = iced::Size::new(150., 120.);
        let button = |x, y| Rectangle::new(Point::new(x, y), iced::Size::new(40., 40.));
        assert_eq!(place(button(20., 20.), menu, window), Point::new(20., 60.));
        assert_eq!(
            place(button(350., 250.), menu, window),
            Point::new(250., 130.)
        );
        let parent = Rectangle::new(Point::new(250., 100.), menu);
        assert_eq!(
            place_nested(parent, 250., 6., menu, window),
            Point::new(102., 180.)
        );
    }
}
