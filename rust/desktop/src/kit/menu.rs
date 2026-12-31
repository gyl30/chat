use super::{Glyph, Kit, Size, Spot, Ui, icon, press};
use crate::{Action, App, appearance::rgb};
use iced::{
    Border, Center, Fill, Point, Rectangle, Shadow, Task, Vector, border,
    widget::{column, container, mouse_area, opaque, pin, responsive, row, space, stack},
};

const EDGE: f32 = 6.;
const ROW: f32 = 36.;
const SEPARATOR: f32 = 11.;
const GLYPH: u16 = 22;
const TEXT_LEFT: f32 = 48.;
const PLAIN_TEXT_LEFT: f32 = 22.;
const TEXT_RIGHT: f32 = 34.;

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
            label: label.into(),
            danger: false,
            strong: false,
            kind: Kind::Choose(Some(Box::new(action))),
        }
    }

    pub(crate) fn submenu(label: impl Into<String>, entries: Vec<Entry>) -> Self {
        Self {
            icon: None,
            label: label.into(),
            danger: false,
            strong: false,
            kind: Kind::Open(entries),
        }
    }

    pub(crate) fn separator() -> Self {
        Self {
            icon: None,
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

    fn height(&self) -> f32 {
        if matches!(self.kind, Kind::Separator) {
            SEPARATOR
        } else {
            ROW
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
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Style {
    /// 带图标列的菜单。
    Menu,
    /// 覆盖在下拉框上的选项列表，宽度与下拉框相同，当前项与下拉框重合。
    Combo { current: usize },
    /// 与上方控件等宽的菜单。
    Wide,
}

#[derive(Clone, Debug)]
pub enum PopupEvent {
    Open(Popup),
    /// 菜单层级和其中的行。
    Hover(usize, usize),
    Choose(usize, usize),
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

    /// 在输入框下方弹出，与输入框等宽。
    pub(crate) fn wide(spot: Spot, entries: Vec<Entry>) -> Action {
        Self::at(spot.bounds, entries, Style::Wide)
    }

    pub(crate) fn combo(spot: Spot, entries: Vec<Entry>, current: usize) -> Action {
        Self::at(spot.bounds, entries, Style::Combo { current })
    }

    fn at(anchor: Rectangle, entries: Vec<Entry>, style: Style) -> Action {
        Action::Popup(PopupEvent::Open(Self {
            anchor,
            entries,
            focus: match style {
                Style::Combo { current } => Some(current),
                _ => None,
            },
            path: Vec::new(),
            style,
        }))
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

    fn key(&mut self, key: Key) -> Option<Action> {
        match key {
            Key::Up | Key::Down => {
                if self.focus.is_none() {
                    self.focus = self.path.pop();
                }
                self.focus = step(self.innermost(), self.focus, key == Key::Down);
            }
            Key::Left => {
                if let Some(parent) = self.path.pop() {
                    self.focus = Some(parent);
                }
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

/// 只有带图标的菜单才留出图标列。
fn text_left(entries: &[Entry]) -> f32 {
    if entries.iter().any(|entry| entry.icon.is_some()) {
        TEXT_LEFT
    } else {
        PLAIN_TEXT_LEFT
    }
}

fn height(entries: &[Entry]) -> f32 {
    2. * EDGE + entries.iter().map(Entry::height).sum::<f32>()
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
fn place_nested(parent: Rectangle, top: f32, menu: iced::Size, window: iced::Size) -> Point {
    let right = parent.x + parent.width - EDGE;
    let x = if right + menu.width <= window.width {
        right
    } else {
        parent.x - menu.width + EDGE
    };
    Point::new(
        x.max(0.),
        (top - EDGE).min(window.height - menu.height).max(0.),
    )
}

impl Kit {
    fn menu_size(self, entries: &[Entry]) -> iced::Size {
        let font = self.regular_font();
        let text = entries
            .iter()
            .map(|entry| self.width(&entry.label, Size::Body, font))
            .fold(0., f32::max);
        iced::Size::new(
            text_left(entries) + text.ceil() + TEXT_RIGHT,
            height(entries),
        )
    }

    fn menu_panel<'a>(
        self,
        entries: &'a [Entry],
        size: iced::Size,
        focus: Option<usize>,
        depth: usize,
    ) -> Ui<'a> {
        let c = self.colors();
        let radius = &self.metrics().radius;
        let rows = entries.iter().enumerate().map(|(index, entry)| {
            if matches!(entry.kind, Kind::Separator) {
                let line = container(space::horizontal().height(1))
                    .width(Fill)
                    .style(move |_| container::background(rgb(c.border)));
                return container(line).padding([5, 14]).into();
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
            let glyph: Ui<'_> = match entry.icon {
                Some(icon) => self.glyph(icon, GLYPH, rgb(ink)).into(),
                None => space::horizontal().width(0).into(),
            };
            let label = self.tinted(
                entry.label.as_str(),
                Size::Body,
                if enabled { c.text } else { c.text_muted },
            );
            let mut line = row![
                glyph,
                space::horizontal()
                    .width(text_left(entries) - EDGE - entry.icon.map_or(0., |_| f32::from(GLYPH))),
                label,
                space::horizontal()
            ]
            .align_y(Center);
            if matches!(entry.kind, Kind::Open(_)) {
                line = line.push(self.glyph(icon!("chevron-right"), 12, rgb(c.text_secondary)));
                line = line.push(space::horizontal().width(8));
            }
            let lit = enabled && focus == Some(index);
            let item = press(line)
                .width(Fill)
                .height(ROW)
                .skip_focus()
                .on_press_maybe(enabled.then_some(Action::Popup(PopupEvent::Choose(depth, index))))
                .paint(move |_, _| super::Face {
                    background: lit.then_some(rgb(c.selected).into()),
                    border: border::rounded(radius.small),
                    ..super::Face::default()
                });
            container(mouse_area(item).on_enter(Action::Popup(PopupEvent::Hover(depth, index))))
                .padding([0., EDGE])
                .into()
        });
        let shadow = Shadow {
            color: rgb(c.shadow).scale_alpha(self.skin.opacity.window_shadow),
            offset: Vector::new(0., f32::from(self.metrics().popup.menu_shadow_offset)),
            blur_radius: f32::from(self.metrics().popup.menu_shadow_blur) / 2.,
        };
        opaque(
            container(column(rows).padding([EDGE, 0.]))
                .width(size.width)
                .height(size.height)
                .style(move |_| container::Style {
                    background: Some(rgb(c.panel).into()),
                    border: Border {
                        radius: radius.menu.into(),
                        ..Border::default()
                    },
                    shadow,
                    ..container::Style::default()
                }),
        )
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
            let mut size = kit.menu_size(&popup.entries);
            let mut anchor = popup.anchor;
            match popup.style {
                Style::Menu => {}
                Style::Wide => size.width = anchor.width,
                Style::Combo { current } => {
                    size.width = anchor.width.max(size.width);
                    let above = EDGE + current as f32 * ROW + ROW / 2.;
                    anchor.y += anchor.height / 2. - above;
                    anchor.height = 0.;
                }
            }
            let at = place(anchor, size, window);
            let mut layers = stack![
                opaque(
                    mouse_area(space::horizontal().width(Fill).height(Fill))
                        .on_press(close.clone())
                        .on_right_press(close.clone())
                ),
                pin(kit.menu_panel(&popup.entries, size, popup.highlight(0), 0)).position(at)
            ];
            let mut parent = Rectangle::new(at, size);
            for (depth, &index) in popup.path.iter().enumerate() {
                let (Some(outer), Some(entries)) = (popup.level(depth), popup.level(depth + 1))
                else {
                    break;
                };
                let top = parent.y + EDGE + outer[..index].iter().map(Entry::height).sum::<f32>();
                let size = kit.menu_size(entries);
                let at = place_nested(parent, top, size, window);
                let panel = kit.menu_panel(entries, size, popup.highlight(depth + 1), depth + 1);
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
            place_nested(parent, 250., menu, window),
            Point::new(106., 180.)
        );
    }
}
