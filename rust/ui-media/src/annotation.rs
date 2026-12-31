//! 截图标注。标注一直保留为图形，可以选中、移动、缩放和改样式，导出时才画进图片。
mod export;
mod paint;
pub use export::{dialog, save};
pub use paint::render;
pub use tiny_skia::Point;

pub const COLORS: [[u8; 3]; 8] = [
    [0xf5, 0x22, 0x2d],
    [0xfa, 0x8c, 0x16],
    [0xfa, 0xdb, 0x14],
    [0x52, 0xc4, 0x1a],
    [0x16, 0x77, 0xff],
    [0x72, 0x2e, 0xd1],
    [0x00, 0x00, 0x00],
    [0xff, 0xff, 0xff],
];
const ARROW_ANGLE: f32 = std::f32::consts::PI / 7.;
const HIT_SLOP: f32 = 4.;
const TEXT_PIXELS: std::ops::RangeInclusive<i32> = 8..=200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Rectangle,
    Ellipse,
    Arrow,
    Pen,
    Mosaic,
    Text,
}

/// `color` 是 `COLORS` 的下标，`size` 是三档粗细之一。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub color: usize,
    pub size: usize,
}

impl Default for Style {
    fn default() -> Self {
        Self { color: 0, size: 1 }
    }
}

impl Style {
    fn stroke(self) -> f32 {
        2. + self.size as f32 * 2.
    }

    pub fn text_pixels(self) -> f32 {
        16. + self.size as f32 * 6.
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn between(a: Point, b: Point) -> Self {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Self::new(x, y, a.x.max(b.x) - x, a.y.max(b.y) - y)
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0. || self.height <= 0.
    }

    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    pub fn grow(self, by: f32) -> Self {
        Self::new(
            self.x - by,
            self.y - by,
            self.width + 2. * by,
            self.height + 2. * by,
        )
    }

    pub fn intersect(self, other: Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let width = self.right().min(other.right()) - x;
        let height = self.bottom().min(other.bottom()) - y;
        Self::new(x, y, width.max(0.), height.max(0.))
    }

    /// 放大后向外取整到像素，并限制在图片内。
    pub fn pixels(self, ratio: f32, image: (u32, u32)) -> Self {
        let a = Point::from_xy((self.x * ratio).floor(), (self.y * ratio).floor());
        let b = Point::from_xy(
            (self.right() * ratio).ceil(),
            (self.bottom() * ratio).ceil(),
        );
        Self::between(a, b).intersect(Self::new(0., 0., image.0 as f32, image.1 as f32))
    }
}

/// 一行文字的尺寸。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    pub ascent: f32,
    pub descent: f32,
    pub width: f32,
}

pub fn measure(text: &str, pixels: f32) -> Line {
    paint::layout(text, pixels, |_, line| line)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub pixels: f32,
    pub baseline: Point,
    /// 高度取主字体的，不受文字内容影响。
    line: Line,
}

impl Label {
    fn new(text: String, pixels: f32, baseline: Point) -> Self {
        let line = Line {
            width: measure(&text, pixels).width,
            ..measure("x", pixels)
        };
        Self {
            text,
            pixels,
            baseline,
            line,
        }
    }

    fn bounds(&self) -> Area {
        let Line {
            ascent,
            descent,
            width,
        } = self.line;
        Area::new(
            self.baseline.x,
            self.baseline.y - ascent,
            width,
            ascent + descent,
        )
    }

    fn resize(&mut self, pixels: f32) {
        *self = Self::new(std::mem::take(&mut self.text), pixels, self.baseline);
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Span(Tool, Point, Point),
    Pen(Vec<Point>),
    Text(Label),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    style: Style,
    shape: Shape,
}

impl Annotation {
    /// 从起点开始画。文字用 `text` 创建。
    pub fn draw(tool: Tool, style: Style, start: Point) -> Self {
        let shape = if tool == Tool::Pen {
            Shape::Pen(vec![start])
        } else {
            Shape::Span(tool, start, start)
        };
        Self { style, shape }
    }

    pub fn text(text: String, pixels: f32, style: Style, baseline: Point) -> Self {
        Self {
            style,
            shape: Shape::Text(Label::new(text, pixels, baseline)),
        }
    }

    pub fn style(&self) -> Style {
        self.style
    }

    pub fn set_style(&mut self, style: Style) {
        if let Shape::Text(label) = &mut self.shape
            && style.size != self.style.size
        {
            label.resize(style.text_pixels());
        }
        self.style = style;
    }

    pub fn label(&self) -> Option<&Label> {
        match &self.shape {
            Shape::Text(label) => Some(label),
            _ => None,
        }
    }

    pub fn drag_to(&mut self, point: Point) {
        match &mut self.shape {
            Shape::Span(_, _, end) => *end = point,
            Shape::Pen(points) => points.push(point),
            Shape::Text(_) => {}
        }
    }

    pub fn is_empty(&self) -> bool {
        match &self.shape {
            Shape::Span(Tool::Arrow, a, b) => a.distance(*b) < 4.,
            Shape::Span(..) => self.bounds().width < 2. || self.bounds().height < 2.,
            Shape::Pen(points) => points.len() < 2,
            Shape::Text(label) => label.text.trim().is_empty(),
        }
    }

    pub fn bounds(&self) -> Area {
        match &self.shape {
            Shape::Span(_, a, b) => Area::between(*a, *b),
            Shape::Pen(points) => {
                let first = points[0];
                let (a, b) = points.iter().fold((first, first), |(a, b), p| {
                    (
                        Point::from_xy(a.x.min(p.x), a.y.min(p.y)),
                        Point::from_xy(b.x.max(p.x), b.y.max(p.y)),
                    )
                });
                Area::between(a, b)
            }
            Shape::Text(label) => label.bounds(),
        }
    }

    /// 点在图形的线条附近。马赛克和文字按整个区域判断。
    pub fn contains(&self, point: Point) -> bool {
        let near = |points: &[Point], width: f32| {
            points
                .windows(2)
                .any(|line| distance(point, line[0], line[1]) <= width / 2. + HIT_SLOP)
        };
        let width = self.style.stroke();
        match &self.shape {
            Shape::Span(Tool::Mosaic, ..) => self.bounds().contains(point),
            Shape::Span(Tool::Arrow, a, b) => near(&[*a, *b], width * 2.),
            Shape::Span(Tool::Ellipse, ..) => {
                let area = self.bounds();
                let outline: Vec<_> = (0..=64)
                    .map(|i| {
                        let (sin, cos) = (i as f32 * std::f32::consts::TAU / 64.).sin_cos();
                        Point::from_xy(
                            area.x + area.width * (1. + cos) / 2.,
                            area.y + area.height * (1. + sin) / 2.,
                        )
                    })
                    .collect();
                near(&outline, width)
            }
            Shape::Span(..) => {
                let [a, b, c, d] = corners(self.bounds());
                near(&[a, b, c, d, a], width)
            }
            Shape::Pen(points) => near(points, width),
            Shape::Text(label) => label.bounds().grow(HIT_SLOP).contains(point),
        }
    }

    pub fn move_by(&mut self, delta: Point) {
        match &mut self.shape {
            Shape::Span(_, a, b) => {
                *a += delta;
                *b += delta;
            }
            Shape::Pen(points) => points.iter_mut().for_each(|p| *p += delta),
            Shape::Text(label) => label.baseline += delta,
        }
    }

    /// 可拖动的控制点：箭头两端，矩形类依次为四角和四边中点，文字四角，画笔没有。
    pub fn handles(&self) -> Vec<Point> {
        match &self.shape {
            Shape::Span(Tool::Arrow, a, b) => vec![*a, *b],
            Shape::Span(_, a, b) => {
                let (x, y) = ((a.x + b.x) / 2., (a.y + b.y) / 2.);
                [
                    (a.x, a.y),
                    (x, a.y),
                    (b.x, a.y),
                    (b.x, y),
                    (b.x, b.y),
                    (x, b.y),
                    (a.x, b.y),
                    (a.x, y),
                ]
                .map(|(x, y)| Point::from_xy(x, y))
                .to_vec()
            }
            Shape::Pen(_) => vec![],
            Shape::Text(label) => corners(label.bounds()).to_vec(),
        }
    }

    pub fn drag_handle(&mut self, index: usize, point: Point) {
        match &mut self.shape {
            Shape::Span(Tool::Arrow, a, b) => *if index == 0 { a } else { b } = point,
            Shape::Span(_, a, b) => {
                match index {
                    0 | 6 | 7 => a.x = point.x,
                    2..=4 => b.x = point.x,
                    _ => {}
                }
                match index {
                    0..=2 => a.y = point.y,
                    4..=6 => b.y = point.y,
                    _ => {}
                }
            }
            Shape::Pen(_) => {}
            Shape::Text(label) => {
                let area = label.bounds();
                let anchor = corners(area)[(index + 2) % 4];
                let scale = ((point.x - anchor.x).abs() / area.width.max(1.))
                    .max((point.y - anchor.y).abs() / area.height.max(1.));
                let pixels = (label.pixels * scale).round() as i32;
                label.resize(pixels.clamp(*TEXT_PIXELS.start(), *TEXT_PIXELS.end()) as f32);
                let size = label.bounds();
                let left = if matches!(index, 1 | 2) {
                    anchor.x
                } else {
                    anchor.x - size.width
                };
                let top = if matches!(index, 2 | 3) {
                    anchor.y
                } else {
                    anchor.y - size.height
                };
                label.baseline = Point::from_xy(left, top + label.line.ascent);
            }
        }
    }
}

fn corners(area: Area) -> [Point; 4] {
    [
        Point::from_xy(area.x, area.y),
        Point::from_xy(area.right(), area.y),
        Point::from_xy(area.right(), area.bottom()),
        Point::from_xy(area.x, area.bottom()),
    ]
}

fn distance(point: Point, a: Point, b: Point) -> f32 {
    let line = b - a;
    let length = line.dot(line);
    let at = if length == 0. {
        0.
    } else {
        ((point - a).dot(line) / length).clamp(0., 1.)
    };
    point.distance(Point::from_xy(a.x + line.x * at, a.y + line.y * at))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point {
        Point::from_xy(x, y)
    }

    fn drawn(tool: Tool, a: Point, b: Point) -> Annotation {
        let mut item = Annotation::draw(tool, Style::default(), a);
        item.drag_to(b);
        item
    }

    #[test]
    fn outlines_are_hit_on_the_line_and_filled_shapes_everywhere() {
        let (a, b, middle) = (at(20., 20.), at(120., 80.), at(70., 50.));
        for (tool, inside) in [
            (Tool::Rectangle, false),
            (Tool::Ellipse, false),
            (Tool::Arrow, true),
            (Tool::Pen, true),
            (Tool::Mosaic, true),
        ] {
            assert_eq!(drawn(tool, a, b).contains(middle), inside, "{tool:?}");
        }
        assert!(drawn(Tool::Rectangle, a, b).contains(at(25., 50.)));
        assert!(!drawn(Tool::Rectangle, a, b).contains(at(27., 50.)));
        assert!(drawn(Tool::Ellipse, a, b).contains(at(70., 20.)));
        assert!(!drawn(Tool::Ellipse, a, b).contains(at(20., 20.)));
    }

    #[test]
    fn handles_resize_and_may_cross_the_opposite_side() {
        let mut item = drawn(Tool::Rectangle, at(20., 20.), at(120., 80.));
        assert_eq!(item.handles().len(), 8);
        item.drag_handle(3, at(10., 999.));
        assert_eq!(item.bounds(), Area::new(10., 20., 10., 60.));
        item.drag_handle(0, at(0., 0.));
        assert_eq!(item.bounds(), Area::new(0., 0., 10., 80.));
        item.move_by(at(5., 6.));
        assert_eq!(item.bounds(), Area::new(5., 6., 10., 80.));

        let mut arrow = drawn(Tool::Arrow, at(0., 0.), at(30., 0.));
        arrow.drag_handle(1, at(0., 40.));
        assert_eq!(arrow.handles(), [at(0., 0.), at(0., 40.)]);
        assert!(
            drawn(Tool::Pen, at(0., 0.), at(9., 9.))
                .handles()
                .is_empty()
        );
    }

    #[test]
    fn tiny_shapes_and_blank_text_are_empty() {
        assert!(drawn(Tool::Mosaic, at(0., 0.), at(1., 50.)).is_empty());
        assert!(drawn(Tool::Arrow, at(0., 0.), at(3., 0.)).is_empty());
        assert!(!drawn(Tool::Arrow, at(0., 0.), at(4., 0.)).is_empty());
        assert!(Annotation::draw(Tool::Pen, Style::default(), at(0., 0.)).is_empty());
        assert!(Annotation::text(" ".into(), 22., Style::default(), at(0., 0.)).is_empty());
    }
}
