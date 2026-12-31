use chat_ui_media::annotation::{self, Annotation, Area, Line, Point, Style, Tool};
use iced::{Size, mouse::Interaction, widget::image::Handle};
use image::RgbaImage;
use std::sync::Arc;

const GRIP: f32 = 5.;
const GAP: f32 = 6.;
const MINIMUM_DRAG: f32 = 3.;
/// 文字输入框左右和下方的留白。
pub const EDITOR_MARGIN: f32 = 2.;

#[derive(Clone, Debug)]
pub enum Input {
    Press(Point),
    Double(Point),
    Context,
    Move(Point),
    Release,
    Leave,
    Delete,
    Tool(Tool),
    Color(usize),
    Size(usize),
    Undo,
    Text(String),
    CommitText,
    CancelText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Finish,
    Copy,
    Save,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Edges {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

impl Edges {
    fn any(self) -> bool {
        self != Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Create,
    Move { from: Area },
    Resize { from: Area, edges: Edges },
    Draw,
    Shift,
    Handle(usize),
}

/// 一个标注和它画好的图片。
#[derive(Clone)]
pub struct Item {
    shape: Annotation,
    pub picture: Handle,
    pub pixels: Area,
}

pub struct TextEditor {
    index: Option<usize>,
    pub text: String,
    pub style: Style,
    pub pixels: f32,
    pub baseline: Point,
}

impl TextEditor {
    fn new(index: Option<usize>, text: String, pixels: f32, style: Style, at: Point) -> Self {
        Self {
            index,
            text,
            style,
            pixels,
            baseline: rounded(at),
        }
    }

    /// 输入框的外框。右侧留出一个字符，便于看到光标。
    pub fn frame(&self, screen: Size) -> Area {
        let metrics = annotation::measure("x", self.pixels);
        let line = annotation::measure("中Ag", self.pixels);
        let above = (line.ascent - metrics.ascent).max(0.).ceil() + 2. + metrics.ascent.round();
        let step = (self.pixels / 2.).round();
        let wanted = annotation::measure(&self.text, self.pixels).width.ceil();
        let x = self.baseline.x - EDITOR_MARGIN;
        Area::new(
            x,
            self.baseline.y - above,
            (wanted + EDITOR_MARGIN * 2. + step)
                .min((screen.width - x).max(1.))
                .max(step * 2.),
            above + line.descent.ceil() + EDITOR_MARGIN,
        )
    }

    /// 当前内容的行高和基线位置，输入框据此与提交后的文字对齐。
    pub fn line(&self) -> Line {
        let text = if self.text.is_empty() {
            "x"
        } else {
            &self.text
        };
        annotation::measure(text, self.pixels)
    }
}

/// 一个屏幕上的选区和标注。坐标以窗口的逻辑像素为单位，相对屏幕左上角。
pub struct Board {
    pub image: Arc<RgbaImage>,
    pub size: Size,
    pub ratio: f32,
    pub selection: Option<Area>,
    pub locked: bool,
    pub cursor: Option<Point>,
    pub tool: Option<Tool>,
    pub style: Style,
    pub items: Vec<Item>,
    pub current: Option<Item>,
    pub editor: Option<TextEditor>,
    selected: Option<usize>,
    history: Vec<Vec<Item>>,
    pending: Vec<Item>,
    modified: bool,
    mode: Option<Mode>,
    press: Point,
    last: Point,
}

fn rounded(p: Point) -> Point {
    Point::from_xy(p.x.round(), p.y.round())
}

/// 工具栏在选区下方右对齐，放不下时放到上方，再不行就放进选区。
pub fn place_toolbar(selection: Area, toolbar: Size, screen: Size) -> Point {
    let mut y = selection.bottom() + GAP;
    if y + toolbar.height > screen.height {
        y = selection.y - GAP - toolbar.height;
    }
    if y < 0. {
        y = selection.bottom() - GAP - toolbar.height;
    }
    Point::from_xy(
        (selection.right() - toolbar.width).clamp(0., (screen.width - toolbar.width).max(0.)),
        y.clamp(0., (screen.height - toolbar.height).max(0.)),
    )
}

impl Board {
    pub fn new(image: Arc<RgbaImage>, size: Size, cursor: Option<Point>) -> Self {
        let origin = Point::from_xy(0., 0.);
        let mut board = Self {
            image,
            size,
            ratio: 1.,
            selection: None,
            locked: false,
            cursor,
            tool: None,
            style: Style::default(),
            items: vec![],
            current: None,
            editor: None,
            selected: None,
            history: vec![],
            pending: vec![],
            modified: false,
            mode: None,
            press: origin,
            last: origin,
        };
        board.resize(size);
        board
    }

    /// 截图按比例放进窗口。窗口正好盖住屏幕时两者大小一致。
    pub fn resize(&mut self, window: Size) {
        let (width, height) = (self.image.width() as f32, self.image.height() as f32);
        self.ratio = (width / window.width).max(height / window.height);
        self.size = Size::new(width / self.ratio, height / self.ratio);
    }

    pub fn screen(&self) -> Area {
        Area::new(0., 0., self.size.width, self.size.height)
    }

    /// 选区的像素大小，与导出的图片一致。
    pub fn pixels(&self, area: Area) -> Area {
        area.pixels(self.ratio, self.image.dimensions())
    }

    pub fn render(&self) -> Option<RgbaImage> {
        let shapes = self.items.iter().map(|item| &item.shape);
        self.selection
            .map(|area| annotation::render(&self.image, self.ratio, area, shapes))
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn dragging(&self) -> bool {
        self.mode.is_some()
    }

    pub fn style_shown(&self) -> bool {
        self.tool.is_some() || self.selected.is_some() || self.editor.is_some()
    }

    pub fn magnifier(&self) -> Option<Point> {
        let visible = match self.mode {
            None => self.selection.is_none(),
            Some(mode) => matches!(mode, Mode::Create | Mode::Resize { .. }),
        };
        self.cursor.filter(|_| visible && !self.locked)
    }

    pub fn shows_grips(&self) -> bool {
        self.tool.is_none() && self.mode != Some(Mode::Draw)
    }

    /// 正在编辑的文字由输入框显示。
    pub fn painted(&self) -> impl Iterator<Item = &Item> {
        let editing = self.editor.as_ref().and_then(|editor| editor.index);
        let items = self.items.iter().enumerate();
        items
            .filter(move |(index, _)| Some(*index) != editing)
            .map(|(_, item)| item)
            .chain(&self.current)
    }

    /// 选中的标注的边框和控制点。箭头只有两端的控制点。
    pub fn selected(&self) -> Option<(Option<Area>, Vec<Point>)> {
        if self.mode == Some(Mode::Draw) {
            return None;
        }
        let shape = &self.items[self.selected?].shape;
        let handles = shape.handles();
        Some(((handles.len() != 2).then(|| shape.bounds()), handles))
    }

    fn item(&self, shape: Annotation) -> Item {
        let (image, pixels) = shape.picture(&self.image, self.ratio);
        Item {
            shape,
            picture: super::handle(image),
            pixels,
        }
    }

    fn change_selected(&mut self, change: impl FnOnce(&mut Annotation)) {
        if let Some(index) = self.selected {
            let mut shape = self.items[index].shape.clone();
            change(&mut shape);
            self.items[index] = self.item(shape);
        }
    }

    fn remember(&mut self) {
        self.history.push(self.items.clone());
    }

    fn begin(&mut self, mode: Mode) {
        self.pending = self.items.clone();
        self.modified = false;
        self.mode = Some(mode);
    }

    fn select(&mut self, index: Option<usize>) {
        self.selected = index;
        if let Some(index) = index {
            self.style = self.items[index].shape.style();
        }
    }

    fn annotation_at(&self, point: Point) -> Option<usize> {
        if !self.selection?.contains(point) {
            return None;
        }
        let editing = self.editor.as_ref().and_then(|editor| editor.index);
        (0..self.items.len())
            .rev()
            .find(|&index| Some(index) != editing && self.items[index].shape.contains(point))
    }

    fn handle_at(&self, point: Point) -> Option<usize> {
        let handles = self.items[self.selected?].shape.handles();
        handles
            .iter()
            .position(|h| (h.x - point.x).abs() + (h.y - point.y).abs() <= GRIP + 1.)
    }

    fn edges_at(&self, point: Point) -> Edges {
        let Some(area) = self
            .selection
            .filter(|area| area.grow(GRIP).contains(point))
        else {
            return Edges::default();
        };
        let near = |at: f32, edge: f32| (at - edge).abs() <= GRIP;
        let left = near(point.x, area.x);
        let top = near(point.y, area.y);
        Edges {
            left,
            right: !left && near(point.x, area.right() - 1.),
            top,
            bottom: !top && near(point.y, area.bottom() - 1.),
        }
    }

    pub fn interaction(&self, point: Point) -> Interaction {
        use Interaction::*;
        if self.locked {
            return Idle;
        }
        let Some(selection) = self.selection else {
            return Crosshair;
        };
        if let Some(handle) = self.handle_at(point) {
            let count = self.items[self.selected.unwrap_or_default()]
                .shape
                .handles();
            return match (count.len(), handle) {
                (4, 0 | 2) | (8, 0 | 4) => ResizingDiagonallyDown,
                (4, _) | (8, 2 | 6) => ResizingDiagonallyUp,
                (8, 1 | 5) => ResizingVertically,
                (8, _) => ResizingHorizontally,
                _ => Move,
            };
        }
        if self.annotation_at(point).is_some() {
            return Move;
        }
        let inside = selection.contains(point);
        match self.tool {
            Some(_) if !inside => return Idle,
            Some(Tool::Text) => return Text,
            Some(_) => return Crosshair,
            Option::None => {}
        }
        match self.edges_at(point) {
            e if (e.left && e.top) || (e.right && e.bottom) => ResizingDiagonallyDown,
            e if (e.right && e.top) || (e.left && e.bottom) => ResizingDiagonallyUp,
            e if e.left || e.right => ResizingHorizontally,
            e if e.any() => ResizingVertically,
            _ if inside => Move,
            _ => Idle,
        }
    }

    pub fn clear(&mut self) {
        *self = Self {
            style: self.style,
            locked: self.locked,
            size: self.size,
            ratio: self.ratio,
            ..Self::new(self.image.clone(), self.size, self.cursor)
        };
    }

    /// 完成、复制和保存之前先提交正在输入的文字，没有选区时不处理。
    pub fn request(&mut self, request: Request) -> Option<Request> {
        self.commit_text();
        self.selection.map(|_| request)
    }

    pub fn update(&mut self, input: Input) -> Option<Request> {
        match input {
            Input::Press(point) => self.press(rounded(point)),
            Input::Double(point) => return self.double(rounded(point)),
            Input::Context => {
                if self.editor.take().is_some() {
                } else if self.selection.is_some() {
                    self.clear();
                } else if !self.locked {
                    return Some(Request::Cancel);
                }
            }
            Input::Move(point) => self.drag(rounded(point)),
            Input::Release => self.release(),
            Input::Leave => self.cursor = None,
            Input::Delete => {
                if let Some(index) = self.selected {
                    self.remember();
                    self.items.remove(index);
                    self.select(None);
                }
            }
            Input::Tool(tool) => {
                self.tool = (self.tool != Some(tool)).then_some(tool);
                self.commit_text();
                self.select(None);
            }
            Input::Color(color) => self.restyle(Style {
                color,
                ..self.style
            }),
            Input::Size(size) => self.restyle(Style { size, ..self.style }),
            Input::Undo => {
                if self.editor.take().is_none()
                    && let Some(items) = self.history.pop()
                {
                    self.items = items;
                    self.select(None);
                }
            }
            Input::Text(text) => {
                if let Some(editor) = &mut self.editor {
                    editor.text = text;
                }
            }
            Input::CommitText => self.commit_text(),
            Input::CancelText => self.editor = None,
        }
        None
    }

    fn restyle(&mut self, style: Style) {
        self.style = style;
        if let Some(editor) = &mut self.editor {
            if editor.style.size != style.size {
                editor.pixels = style.text_pixels();
            }
            editor.style = style;
        } else if let Some(index) = self.selected
            && self.items[index].shape.style() != style
        {
            self.remember();
            self.change_selected(|shape| shape.set_style(style));
        }
    }

    fn press(&mut self, point: Point) {
        self.cursor = Some(point);
        if self.locked {
            return;
        }
        self.commit_text();
        self.press = point;
        self.last = point;
        let Some(selection) = self.selection else {
            self.mode = Some(Mode::Create);
            return;
        };
        if let Some(handle) = self.handle_at(point) {
            self.begin(Mode::Handle(handle));
            return;
        }
        if let Some(hit) = self.annotation_at(point) {
            self.select(Some(hit));
            self.begin(Mode::Shift);
            return;
        }
        self.select(None);
        let inside = selection.contains(point);
        match self.tool {
            None => {
                let edges = self.edges_at(point);
                if edges.any() {
                    let from = selection;
                    self.mode = Some(Mode::Resize { from, edges });
                } else if inside {
                    self.mode = Some(Mode::Move { from: selection });
                }
            }
            Some(_) if !inside => {}
            Some(Tool::Text) => {
                let pixels = self.style.text_pixels();
                let middle = annotation::measure("x", pixels).ascent / 2.;
                let baseline = Point::from_xy(point.x, point.y + middle);
                self.editor = Some(TextEditor::new(
                    None,
                    String::new(),
                    pixels,
                    self.style,
                    baseline,
                ));
            }
            Some(tool) => {
                self.current = Some(self.item(Annotation::draw(tool, self.style, point)));
                self.mode = Some(Mode::Draw);
            }
        }
    }

    fn double(&mut self, point: Point) -> Option<Request> {
        if !self.locked {
            if let Some(index) = self.annotation_at(point)
                && let Some(label) = self.items[index].shape.label().cloned()
            {
                self.commit_text();
                self.style = self.items[index].shape.style();
                self.select(None);
                self.editor = Some(TextEditor::new(
                    Some(index),
                    label.text,
                    label.pixels,
                    self.style,
                    label.baseline,
                ));
                return None;
            }
            let inside = self.selection.is_some_and(|area| area.contains(point));
            if inside && self.tool != Some(Tool::Text) {
                return self.request(Request::Finish);
            }
        }
        self.press(point);
        None
    }

    fn drag(&mut self, point: Point) {
        self.cursor = Some(point);
        let delta = point - self.press;
        let screen = self.screen();
        match self.mode {
            None => {}
            Some(Mode::Create) => {
                if delta.x.abs() + delta.y.abs() >= MINIMUM_DRAG {
                    let end = Point::from_xy(point.x + 1., point.y + 1.);
                    self.selection = Some(Area::between(self.press, end).intersect(screen));
                }
            }
            Some(Mode::Move { from }) => {
                let limit = |at: f32, size: f32, all: f32| at.clamp(0., (all - size).max(0.));
                self.selection = Some(Area {
                    x: limit(from.x + delta.x, from.width, screen.width),
                    y: limit(from.y + delta.y, from.height, screen.height),
                    ..from
                });
            }
            Some(Mode::Resize { from, edges }) => {
                let by = |on: bool, delta: f32| if on { delta } else { 0. };
                let area = Area::between(
                    Point::from_xy(
                        from.x + by(edges.left, delta.x),
                        from.y + by(edges.top, delta.y),
                    ),
                    Point::from_xy(
                        from.right() + by(edges.right, delta.x),
                        from.bottom() + by(edges.bottom, delta.y),
                    ),
                )
                .intersect(screen);
                if !area.is_empty() {
                    self.selection = Some(area);
                }
            }
            Some(Mode::Draw) => {
                if let Some(mut shape) = self.current.take().map(|item| item.shape) {
                    shape.drag_to(point);
                    self.current = Some(self.item(shape));
                }
            }
            Some(Mode::Shift) => {
                let step = point - self.last;
                self.change_selected(|shape| shape.move_by(step));
                self.last = point;
                self.modified = true;
            }
            Some(Mode::Handle(index)) => {
                self.change_selected(|shape| shape.drag_handle(index, point));
                self.modified = true;
            }
        }
    }

    fn release(&mut self) {
        let Some(mode) = self.mode.take() else {
            return;
        };
        let pending = std::mem::take(&mut self.pending);
        match mode {
            Mode::Create => {
                self.selection = self
                    .selection
                    .filter(|a| a.width >= MINIMUM_DRAG && a.height >= MINIMUM_DRAG)
                    .or(Some(self.screen()));
            }
            Mode::Shift | Mode::Handle(_) if self.modified => self.history.push(pending),
            Mode::Draw => {
                if let Some(item) = self.current.take().filter(|item| !item.shape.is_empty()) {
                    self.remember();
                    self.items.push(item);
                    self.select(Some(self.items.len() - 1));
                }
            }
            _ => {}
        }
    }

    fn commit_text(&mut self) {
        let Some(editor) = self.editor.take() else {
            return;
        };
        let shape = Annotation::text(editor.text, editor.pixels, editor.style, editor.baseline);
        match editor.index {
            Some(index) if self.items[index].shape == shape => {}
            Some(index) => {
                self.remember();
                if shape.is_empty() {
                    self.items.remove(index);
                } else {
                    self.items[index] = self.item(shape);
                }
            }
            None if shape.is_empty() => {}
            None => {
                self.remember();
                let item = self.item(shape);
                self.items.push(item);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point {
        Point::from_xy(x, y)
    }

    fn board() -> Board {
        let image = RgbaImage::from_pixel(400, 300, image::Rgba([200, 210, 220, 255]));
        Board::new(Arc::new(image), Size::new(400., 300.), None)
    }

    fn drag(board: &mut Board, a: Point, b: Point) {
        board.update(Input::Press(a));
        board.update(Input::Move(b));
        board.update(Input::Release);
    }

    fn selected() -> Board {
        let mut board = board();
        drag(&mut board, at(50., 40.), at(249., 189.));
        board
    }

    #[test]
    fn toolbar_goes_below_then_above_then_inside() {
        let bar = Size::new(200., 40.);
        let screen = Size::new(800., 600.);
        let place = |x, y, w, h| {
            let p = place_toolbar(Area::new(x, y, w, h), bar, screen);
            (p.x, p.y)
        };
        assert_eq!(place(100., 100., 400., 300.), (300., 406.));
        assert_eq!(place(100., 300., 400., 280.), (300., 254.));
        assert_eq!(place(100., 10., 400., 580.), (300., 544.));
        assert_eq!(place(0., 100., 50., 50.), (0., 156.));
        assert_eq!(place(0., 0., 800., 600.), (600., 554.));
    }

    #[test]
    fn a_click_selects_the_screen_and_edges_resize_it() {
        let mut board = board();
        board.update(Input::Press(at(10., 10.)));
        board.update(Input::Move(at(11., 11.)));
        board.update(Input::Release);
        assert_eq!(board.selection, Some(Area::new(0., 0., 400., 300.)));

        let mut board = selected();
        assert_eq!(board.selection, Some(Area::new(50., 40., 200., 150.)));
        drag(&mut board, at(252., 100.), at(272., 140.));
        assert_eq!(board.selection, Some(Area::new(50., 40., 220., 150.)));
        drag(&mut board, at(50., 40.), at(300., 60.));
        assert_eq!(board.selection, Some(Area::new(270., 60., 30., 130.)));
        drag(&mut board, at(285., 100.), at(-500., 900.));
        assert_eq!(board.selection, Some(Area::new(0., 170., 30., 130.)));
    }

    #[test]
    fn annotations_can_be_moved_restyled_removed_and_undone() {
        let mut board = selected();
        board.update(Input::Tool(Tool::Rectangle));
        drag(&mut board, at(80., 60.), at(140., 100.));
        assert!(board.selected().is_some());
        drag(&mut board, at(100., 60.), at(110., 70.));
        assert_eq!(board.items[0].shape.bounds(), Area::new(90., 70., 60., 40.));
        board.update(Input::Color(4));
        assert_eq!(board.items[0].shape.style().color, 4);
        board.update(Input::Delete);
        assert!(board.items.is_empty());
        for bounds in [90., 90., 80.] {
            board.update(Input::Undo);
            assert_eq!(board.items[0].shape.bounds().x, bounds);
        }
        board.update(Input::Undo);
        assert!(board.items.is_empty() && !board.can_undo());
    }

    #[test]
    fn text_is_typed_in_place_and_edited_by_double_click() {
        let mut board = selected();
        board.update(Input::Tool(Tool::Text));
        board.update(Input::Press(at(100., 100.)));
        board.update(Input::Release);
        board.update(Input::CommitText);
        assert!(board.items.is_empty());
        board.update(Input::Press(at(100., 100.)));
        board.update(Input::Text("Agx".into()));
        board.update(Input::CommitText);
        assert_eq!(board.items.len(), 1);
        assert!(board.update(Input::Double(at(103., 100.))).is_none());
        assert_eq!(board.editor.as_ref().unwrap().text, "Agx");
        assert_eq!(board.painted().count(), 0);
        board.update(Input::Text("other".into()));
        board.update(Input::CancelText);
        assert_eq!(board.items[0].shape.label().unwrap().text, "Agx");
    }

    #[test]
    fn right_click_steps_back_and_double_click_finishes() {
        let mut board = selected();
        assert!(board.request(Request::Save).is_some());
        board.update(Input::Tool(Tool::Text));
        board.update(Input::Press(at(100., 100.)));
        board.update(Input::Context);
        assert!(board.editor.is_none() && board.selection.is_some());
        board.update(Input::Tool(Tool::Text));
        assert_eq!(
            board.update(Input::Double(at(100., 100.))),
            Some(Request::Finish)
        );
        board.update(Input::Context);
        assert!(board.selection.is_none());
        assert!(board.request(Request::Finish).is_none());
        board.locked = true;
        assert!(board.update(Input::Context).is_none());
        board.locked = false;
        assert_eq!(board.update(Input::Context), Some(Request::Cancel));
    }

    #[test]
    fn a_scaled_screen_exports_physical_pixels() {
        let mut board = board();
        board.resize(Size::new(200., 200.));
        assert_eq!((board.ratio, board.size.height), (2., 150.));
        drag(&mut board, at(10., 10.), at(59., 39.));
        assert_eq!(board.render().unwrap().dimensions(), (100, 60));
    }
}
