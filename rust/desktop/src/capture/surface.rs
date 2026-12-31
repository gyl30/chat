use super::{
    CaptureAction,
    board::{Board, Input, Request, place_toolbar},
};
use crate::{Action, view::Ui};
use chat_ui_media::annotation::{self, Area, Point};
use iced::{
    Color, Element, Event, Font, Length, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Text, Widget,
        image::{FilterMethod, Image, Renderer as _},
        layout::{Limits, Node},
        overlay, renderer,
        text::{Alignment, LineHeight, Renderer as _, Shaping, Wrapping},
        widget::{Operation, Tree, tree},
    },
    alignment, border,
    keyboard::{self, key::Named},
    mouse,
    widget::image::Handle,
    window,
};
use std::time::{Duration, Instant};

pub const ACCENT: Color = Color::from_rgb8(0x23, 0x62, 0xc8);
const TILE: u32 = 256;
const LENS_CELLS: i32 = 25;
const LENS_ZOOM: f32 = 5.;
const LENS_SIDE: f32 = LENS_CELLS as f32 * LENS_ZOOM;
const LENS_INFO: f32 = 38.;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// 截图切成小块显示。软件渲染只重画与变化区域相交的图片，整张图片每次都要重画全屏。
pub fn tiles(image: &image::RgbaImage) -> Vec<(Handle, Area)> {
    let (width, height) = image.dimensions();
    let steps = |size: u32| (0..size).step_by(TILE as usize);
    steps(height)
        .flat_map(|y| steps(width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let (w, h) = (TILE.min(width - x), TILE.min(height - y));
            let tile = image::imageops::crop_imm(image, x, y, w, h).to_image();
            let area = Area::new(x as f32, y as f32, w as f32, h as f32);
            (super::handle(tile), area)
        })
        .collect()
}

pub enum Place {
    /// 跟随选区的工具栏。
    Toolbar,
    At(Point),
    Center,
}

/// 盖住一个屏幕的画面：截图、选区、标注和放大镜，上面放工具栏和文字输入框。
pub(super) struct Surface<'a> {
    pub board: &'a Board,
    pub tiles: &'a [(Handle, Area)],
    pub window: window::Id,
    pub places: Vec<Place>,
    pub children: Vec<Ui<'a>>,
    /// 正在保存或显示提示时，选区和标注不响应操作。
    pub blocked: bool,
}

#[derive(Default)]
struct State {
    /// 按事件顺序记录的指针位置。iced 会合并事件，按下时传入的指针可能已经移到后面的位置。
    pointer: Option<iced::Point>,
    last_click: Option<(Instant, Point)>,
}

fn point(p: iced::Point, bounds: Rectangle) -> Point {
    Point::from_xy(p.x - bounds.x, p.y - bounds.y)
}

fn fill(renderer: &mut Renderer, bounds: Rectangle, color: Color, radius: f32) {
    if bounds.width > 0. && bounds.height > 0. {
        let quad = renderer::Quad {
            bounds,
            border: border::rounded(radius),
            ..renderer::Quad::default()
        };
        renderer.fill_quad(quad, color);
    }
}

fn outline(renderer: &mut Renderer, area: Rectangle, color: Color) {
    let Rectangle {
        x,
        y,
        width,
        height,
    } = area;
    for (x, y, width, height) in [
        (x, y, width, 1.),
        (x, y + height - 1., width, 1.),
        (x, y + 1., 1., height - 2.),
        (x + width - 1., y + 1., 1., height - 2.),
    ] {
        let bounds = Rectangle {
            x,
            y,
            width,
            height,
        };
        fill(renderer, bounds, color, 0.);
    }
}

fn dashed(renderer: &mut Renderer, area: Rectangle, color: Color) {
    let dashes = |length: f32| {
        (0..(length / 6.).ceil() as i32).map(move |i| {
            let start = i as f32 * 6.;
            (start, (length - start).min(4.))
        })
    };
    for y in [area.y, area.y + area.height - 1.] {
        for (start, length) in dashes(area.width) {
            let dash = Rectangle::new(iced::Point::new(area.x + start, y), Size::new(length, 1.));
            fill(renderer, dash, color, 0.);
        }
    }
    for x in [area.x, area.x + area.width - 1.] {
        for (start, length) in dashes(area.height) {
            let dash = Rectangle::new(iced::Point::new(x, area.y + start), Size::new(1., length));
            fill(renderer, dash, color, 0.);
        }
    }
}

fn label(renderer: &mut Renderer, value: String, size: f32, bounds: Rectangle) {
    let text = Text {
        content: value,
        bounds: bounds.size(),
        size: size.into(),
        line_height: LineHeight::Relative(1.17),
        font: Font::DEFAULT,
        align_x: Alignment::Center,
        align_y: alignment::Vertical::Center,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::None,
    };
    renderer.fill_text(text, bounds.center(), Color::WHITE, bounds);
}

impl Surface<'_> {
    fn send(&self, shell: &mut Shell<'_, Action>, input: Input) {
        let input = CaptureAction::Board(self.window, input);
        shell.publish(Action::Capture(input));
        shell.capture_event();
    }

    fn request(&self, shell: &mut Shell<'_, Action>, request: Request) {
        let request = CaptureAction::Request(self.window, request);
        shell.publish(Action::Capture(request));
        shell.capture_event();
    }

    fn key(&self, event: &keyboard::Event, shell: &mut Shell<'_, Action>) {
        let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
            return;
        };
        let editing = self.board.editor.is_some();
        match key.as_ref() {
            keyboard::Key::Named(Named::Escape) if editing => self.send(shell, Input::CancelText),
            keyboard::Key::Named(Named::Enter) if editing => self.send(shell, Input::CommitText),
            keyboard::Key::Character("s") if modifiers.command() => {
                self.request(shell, Request::Save);
            }
            _ if editing => {}
            keyboard::Key::Named(Named::Escape) => self.request(shell, Request::Cancel),
            keyboard::Key::Named(Named::Enter) => self.request(shell, Request::Finish),
            keyboard::Key::Named(Named::Delete | Named::Backspace) => {
                self.send(shell, Input::Delete);
            }
            keyboard::Key::Character("z") if modifiers.command() => self.send(shell, Input::Undo),
            keyboard::Key::Character("c") if modifiers.command() => {
                self.request(shell, Request::Copy);
            }
            _ => {}
        }
    }

    fn mouse(
        &self,
        state: &mut State,
        event: &mouse::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Action>,
    ) {
        use mouse::{Button, Event::*};
        match event {
            CursorMoved { position } => state.pointer = Some(*position),
            CursorLeft => state.pointer = None,
            _ => {}
        }
        let at = state
            .pointer
            .or(cursor.position())
            .map(|p| point(p, bounds));
        match event {
            ButtonPressed(Button::Left) => {
                let Some(at) = at else { return };
                let now = Instant::now();
                let double = state.last_click.take().is_some_and(|(then, last)| {
                    now - then <= DOUBLE_CLICK && last.distance(at) <= 5.
                });
                if double {
                    self.send(shell, Input::Double(at));
                } else {
                    state.last_click = Some((now, at));
                    self.send(shell, Input::Press(at));
                }
            }
            ButtonPressed(Button::Right) => self.send(shell, Input::Context),
            ButtonReleased(Button::Left) if self.board.dragging() => {
                self.send(shell, Input::Release);
            }
            CursorMoved { position }
                if self.board.dragging()
                    || self.board.selection.is_none() && !self.board.locked =>
            {
                self.send(shell, Input::Move(point(*position, bounds)));
            }
            CursorLeft if self.board.cursor.is_some() => self.send(shell, Input::Leave),
            _ => {}
        }
    }

    fn draw_selection(&self, renderer: &mut Renderer, selection: Area, origin: Vector) {
        let area = rectangle(selection) + origin;
        outline(renderer, area, ACCENT);
        if self.board.shows_grips() {
            let steps = |start: f32, size: f32| {
                let last = start + size - 1.;
                [start, ((start + last) / 2.).floor(), last]
            };
            let (xs, ys) = (steps(area.x, area.width), steps(area.y, area.height));
            for (i, x) in xs.into_iter().enumerate() {
                for (j, y) in ys.into_iter().enumerate() {
                    if (i, j) != (1, 1) {
                        self.draw_grip(renderer, x, y, Color::WHITE, ACCENT);
                    }
                }
            }
        }
        if let Some((frame, handles)) = self.board.selected() {
            if let Some(frame) = frame {
                let mut frame = rectangle(frame.grow(3.)) + origin;
                (frame.x, frame.y) = (frame.x.round(), frame.y.round());
                frame.width = frame.width.round() + 1.;
                frame.height = frame.height.round() + 1.;
                dashed(renderer, frame, ACCENT);
            }
            for handle in handles {
                let (x, y) = (handle.x + origin.x, handle.y + origin.y);
                self.draw_grip(renderer, x.floor(), y.floor(), ACCENT, Color::WHITE);
            }
        }
    }

    fn draw_grip(&self, renderer: &mut Renderer, x: f32, y: f32, line: Color, inside: Color) {
        let grip = Rectangle::new(iced::Point::new(x - 3., y - 3.), Size::new(7., 7.));
        fill(renderer, grip, line, 0.);
        fill(renderer, grip.shrink(1.), inside, 0.);
    }

    fn draw_size(&self, renderer: &mut Renderer, selection: Area, origin: Vector) {
        let pixels = self.board.pixels(selection);
        let text = format!("{} × {}", pixels.width, pixels.height);
        let line = annotation::measure(&text, 12.);
        let size = Size::new(
            line.width.round() + 12.,
            (line.ascent + line.descent).round() + 6.,
        );
        let above = selection.y - size.height - 4.;
        let at = if above < 0. {
            iced::Point::new(selection.x + 4., selection.y + 4.)
        } else {
            iced::Point::new(selection.x, above)
        };
        let area = Rectangle::new(at, size) + origin;
        fill(renderer, area, Color::BLACK.scale_alpha(180. / 255.), 3.);
        label(renderer, text, 12., area);
    }

    fn draw_lens(&self, renderer: &mut Renderer, cursor: Point, bounds: Rectangle) {
        let board = self.board;
        let (x, y) = (
            (cursor.x * board.ratio) as i32,
            (cursor.y * board.ratio) as i32,
        );
        let color = |x: i32, y: i32| {
            let pixel = u32::try_from(x).ok().zip(u32::try_from(y).ok());
            pixel
                .and_then(|(x, y)| board.image.get_pixel_checked(x, y))
                .map_or(image::Rgba([0, 0, 0, 255]), |pixel| *pixel)
        };
        // 按实际像素放大后再画：渲染器会把图片位置对齐到图片自身的像素。
        let side = (LENS_SIDE * board.ratio).round() as u32;
        let cell = |i: u32| i as i32 * LENS_CELLS / side as i32 - LENS_CELLS / 2;
        let zoomed = image::RgbaImage::from_fn(side, side, |i, j| color(x + cell(i), y + cell(j)));
        let at = lens_position(cursor, board.size);
        let lens = Rectangle::new(
            iced::Point::new(bounds.x + at.x, bounds.y + at.y),
            Size::new(LENS_SIDE, LENS_SIDE),
        );
        draw_image(renderer, super::handle(zoomed), lens, board.ratio);
        renderer.with_layer(bounds, |renderer| {
            let middle = (LENS_CELLS / 2) as f32 * LENS_ZOOM;
            let cross = Color::from_rgba8(35, 98, 200, 120. / 255.);
            for (offset, size) in [
                (Vector::new(middle, 0.), Size::new(LENS_ZOOM, LENS_SIDE)),
                (Vector::new(0., middle), Size::new(LENS_SIDE, LENS_ZOOM)),
            ] {
                fill(
                    renderer,
                    Rectangle::new(lens.position() + offset, size),
                    cross,
                    0.,
                );
            }
            outline(renderer, lens, Color::WHITE);
            let info = Rectangle {
                y: lens.y + LENS_SIDE,
                height: LENS_INFO,
                ..lens
            };
            fill(renderer, info, Color::BLACK.scale_alpha(190. / 255.), 0.);
            let [r, g, b, _] = color(x, y).0;
            let text = format!("({x}, {y})\nRGB({r}, {g}, {b})");
            label(renderer, text, 11., info);
        });
    }
}

/// 放大镜在指针右下方，靠近屏幕边缘时翻到另一侧。
fn lens_position(cursor: Point, screen: Size) -> Point {
    let mut at = Point::from_xy(cursor.x + 20., cursor.y + 20.);
    if at.x + LENS_SIDE > screen.width {
        at.x = cursor.x - 19. - LENS_SIDE;
    }
    if at.y + LENS_SIDE + LENS_INFO > screen.height {
        at.y = cursor.y - 19. - LENS_INFO - LENS_SIDE;
    }
    at
}

fn rectangle(area: Area) -> Rectangle {
    Rectangle {
        x: area.x,
        y: area.y,
        width: area.width,
        height: area.height,
    }
}

fn draw_image(renderer: &mut Renderer, handle: Handle, mut bounds: Rectangle, ratio: f32) {
    // 位置会被截断到像素，加上少许偏移避免浮点误差让图片错开一个像素。
    bounds.x += 0.25 / ratio;
    bounds.y += 0.25 / ratio;
    let image = Image::new(handle).filter_method(FilterMethod::Linear);
    renderer.draw_image(image, bounds, bounds);
}

impl Widget<Action, Theme, Renderer> for Surface<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.board.size.width),
            Length::Fixed(self.board.size.height),
        )
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, _: &Limits) -> Node {
        let screen = self.board.size;
        let limits = Limits::new(Size::ZERO, screen);
        let nodes = self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(&self.places)
            .map(|((child, tree), place)| {
                let node = child.as_widget_mut().layout(tree, renderer, &limits);
                let size = node.size();
                let at = match place {
                    Place::At(at) => *at,
                    Place::Center => Point::from_xy(
                        ((screen.width - size.width) / 2.).round(),
                        ((screen.height - size.height) / 2.).round(),
                    ),
                    Place::Toolbar => {
                        let selection = self.board.selection.unwrap_or_default();
                        place_toolbar(selection, size, screen)
                    }
                };
                node.move_to((at.x, at.y))
            })
            .collect();
        Node::with_children(screen, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        for ((child, tree), layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child
                .as_widget_mut()
                .operate(tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
        if let Event::Keyboard(event) = event {
            let dismiss = matches!(
                event,
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(Named::Escape | Named::Enter),
                    ..
                }
            );
            if !self.blocked {
                self.key(event, shell);
            } else if dismiss {
                shell.publish(Action::Capture(CaptureAction::Dismiss));
                shell.capture_event();
            }
        }
        if shell.is_event_captured() {
            return;
        }
        for ((child, tree), layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
        let covered = layout
            .children()
            .any(|child| cursor.is_over(child.bounds()));
        if let Event::Mouse(event) = event
            && !shell.is_event_captured()
            && !self.blocked
            && (!covered || self.board.dragging())
        {
            let state = tree.state.downcast_mut();
            self.mouse(state, event, layout.bounds(), cursor, shell);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        for ((child, tree), layout) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            if cursor.is_over(layout.bounds()) {
                let child = child.as_widget();
                return match child.mouse_interaction(tree, layout, cursor, viewport, renderer) {
                    mouse::Interaction::Text => mouse::Interaction::Text,
                    _ => mouse::Interaction::Idle,
                };
            }
        }
        match cursor.position_in(layout.bounds()) {
            Some(p) if !self.blocked => self.board.interaction(Point::from_xy(p.x, p.y)),
            _ => mouse::Interaction::Idle,
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let board = self.board;
        let bounds = layout.bounds();
        let origin = Vector::new(bounds.x, bounds.y);
        let on_screen = |area: Area| {
            let Area {
                x,
                y,
                width,
                height,
            } = area;
            Rectangle {
                x: bounds.x + x / board.ratio,
                y: bounds.y + y / board.ratio,
                width: width / board.ratio,
                height: height / board.ratio,
            }
        };
        renderer.with_layer(bounds, |renderer| {
            for (handle, area) in self.tiles {
                draw_image(renderer, handle.clone(), on_screen(*area), board.ratio);
            }
        });
        let selection = board.selection.unwrap_or_default();
        renderer.with_layer(rectangle(selection) + origin, |renderer| {
            for item in board.painted() {
                draw_image(
                    renderer,
                    item.picture.clone(),
                    on_screen(item.pixels),
                    board.ratio,
                );
            }
        });
        renderer.with_layer(bounds, |renderer| {
            let shade = Color::BLACK.scale_alpha(110. / 255.);
            let hole = rectangle(selection) + origin;
            let (right, bottom) = (hole.x + hole.width, hole.y + hole.height);
            for (x, y, right, bottom) in [
                (bounds.x, bounds.y, bounds.x + bounds.width, hole.y),
                (
                    bounds.x,
                    bottom,
                    bounds.x + bounds.width,
                    bounds.y + bounds.height,
                ),
                (bounds.x, hole.y, hole.x, bottom),
                (right, hole.y, bounds.x + bounds.width, bottom),
            ] {
                let area = Rectangle {
                    x,
                    y,
                    width: right - x,
                    height: bottom - y,
                };
                fill(renderer, area, shade, 0.);
            }
            if let Some(selection) = board.selection {
                self.draw_selection(renderer, selection, origin);
                self.draw_size(renderer, selection, origin);
            }
            if let Some(editor) = &board.editor {
                let frame = editor.frame(board.size);
                let frame = Area::new(
                    frame.x - 1.,
                    frame.y - 1.,
                    frame.width + 2.,
                    frame.height + 2.,
                );
                dashed(renderer, rectangle(frame) + origin, style.text_color);
            }
        });
        if let Some(cursor) = board.magnifier() {
            renderer.with_layer(bounds, |renderer| self.draw_lens(renderer, cursor, bounds));
        }
        for ((child, tree), layout) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            renderer.with_layer(layout.bounds(), |renderer| {
                child
                    .as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, viewport);
            });
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Action, Theme, Renderer>> {
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<Surface<'a>> for Ui<'a> {
    fn from(surface: Surface<'a>) -> Self {
        Element::new(surface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lens_flips_at_the_right_and_bottom_edges() {
        let screen = Size::new(1280., 860.);
        let place = |x, y| lens_position(Point::from_xy(x, y), screen);
        assert_eq!(place(300., 300.), Point::from_xy(320., 320.));
        assert_eq!(place(1250., 840.), Point::from_xy(1106., 658.));
    }

    #[test]
    fn tiles_cover_the_image_once() {
        let image = image::RgbaImage::new(600, 300);
        let areas: Vec<_> = tiles(&image).into_iter().map(|(_, area)| area).collect();
        assert_eq!(areas.len(), 6);
        assert_eq!(areas[5], Area::new(512., 256., 88., 44.));
        let covered: f32 = areas.iter().map(|a| a.width * a.height).sum();
        assert_eq!(covered, 600. * 300.);
    }
}
