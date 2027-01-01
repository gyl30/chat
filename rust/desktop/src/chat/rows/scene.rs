use crate::{
    appearance::rgb,
    kit::{Kit, LINE, Size},
};
use chat_theme::Rgb;
use iced::{
    Color, Point, Rectangle, Renderer, Vector,
    advanced::{
        Renderer as _,
        graphics::{
            geometry::{Cache, Fill, Frame, LineCap, LineJoin, Path, Renderer as _, Stroke},
            text::{Paragraph, Raw, Renderer as _, cosmic_text::Buffer},
        },
        image::{self, Handle, Renderer as _},
        renderer::Quad,
        text::{
            Alignment, LineHeight, Paragraph as _, Renderer as _, Shaping, Span, Text, Wrapping,
        },
    },
    alignment::Vertical,
    border::{self, Radius},
};
use std::{cell::OnceCell, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

/// Qt 把彩色表情的宽度缩到字号，文字渲染器则保留字体自己的宽度。
const EMOJI_SCALE: f32 = 0.88;

/// 全是表情的一行按表情字体的行高排版。
pub fn only_emoji(content: &str) -> bool {
    !content.is_empty() && with_emoji(content, 1.).all(|part| part.size.is_some())
}

/// 把文字分成普通部分和缩小的表情。
pub fn with_emoji(content: &str, size: f32) -> impl Iterator<Item = Span<'static, String>> {
    let emoji = |part: &str| {
        part.contains('\u{fe0f}') || part.starts_with(|c| ('\u{1f000}'..='\u{1faff}').contains(&c))
    };
    let mut parts: Vec<(bool, String)> = Vec::new();
    for part in content.graphemes(true) {
        match parts.last_mut() {
            Some((kind, text)) if *kind == emoji(part) => text.push_str(part),
            _ => parts.push((emoji(part), part.into())),
        }
    }
    parts.into_iter().map(move |(small, text)| Span {
        size: small.then_some((size * EMOJI_SCALE).into()),
        ..Span::new(text)
    })
}

pub fn paragraph(
    content: &str,
    size: f32,
    line: f32,
    font: iced::Font,
    width: Option<f32>,
) -> Paragraph {
    let spans: Vec<_> = with_emoji(content, size).collect();
    Paragraph::with_spans(Text {
        content: spans.as_slice(),
        bounds: iced::Size::new(width.unwrap_or(f32::INFINITY), f32::INFINITY),
        size: size.into(),
        line_height: LineHeight::Absolute(line.into()),
        font,
        align_x: Alignment::Default,
        align_y: Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: if width.is_some() {
            Wrapping::WordOrGlyph
        } else {
            Wrapping::None
        },
    })
}

/// 行高取整后基线不在整数位置，字会偏低一个像素。返回需要上移的距离。
/// 等宽字体的行高另行计算，Qt 对它的上伸部向下取整。
pub fn lift(paragraph: &Paragraph) -> f32 {
    let size = paragraph.size().0;
    let line = paragraph.buffer().metrics().line_height;
    let ascent = size * 1.16;
    let extra = (line - size * LINE) / 2. + ascent - ascent.round();
    if extra.abs() < 1. { extra } else { 1. }
}

/// 用线条画出的图形，或填充的形状。
pub struct Shape {
    path: Path,
    fill: Option<Color>,
    stroke: Option<(Color, f32)>,
}

impl Shape {
    pub fn fill(path: Path, color: Color) -> Self {
        Self {
            path,
            fill: Some(color),
            stroke: None,
        }
    }

    pub fn stroke(path: Path, color: Color, width: f32) -> Self {
        Self {
            path,
            fill: None,
            stroke: Some((color, width)),
        }
    }

    pub fn draw(&self, frame: &mut Frame<Renderer>) {
        if let Some(color) = self.fill {
            frame.fill(&self.path, Fill::from(color));
        }
        if let Some((color, width)) = self.stroke {
            frame.stroke(
                &self.path,
                Stroke::default()
                    .with_color(color)
                    .with_width(width)
                    .with_line_cap(LineCap::Round)
                    .with_line_join(LineJoin::Round),
            );
        }
    }

    /// 依次经过各点的折线，端点和转角为圆形。
    pub fn line(points: &[(f32, f32)], color: Color, width: f32) -> Self {
        Self::stroke(polyline(points, false), color, width)
    }

    pub fn polygon(points: &[(f32, f32)], color: Color) -> Self {
        Self::fill(polyline(points, true), color)
    }

    pub fn arc(area: Rectangle, start: f32, sweep: f32, color: Color, width: f32) -> Self {
        let path = Path::new(|path| {
            path.arc(iced::widget::canvas::path::Arc {
                center: area.center(),
                radius: area.width / 2.,
                start_angle: iced::Degrees(start).into(),
                end_angle: iced::Degrees(start + sweep).into(),
            });
        });
        Self::stroke(path, color, width)
    }
}

fn polyline(points: &[(f32, f32)], close: bool) -> Path {
    Path::new(|path| {
        for (index, &(x, y)) in points.iter().enumerate() {
            if index == 0 {
                path.move_to(Point::new(x, y));
            } else {
                path.line_to(Point::new(x, y));
            }
        }
        if close {
            path.close();
        }
    })
}

struct Label {
    paragraph: Paragraph,
    buffer: OnceCell<Arc<Buffer>>,
    at: Point,
    color: Color,
}

impl Label {
    fn draw(&self, renderer: &mut Renderer, offset: Vector, clip: Rectangle, scroll: Option<f32>) {
        let position = self.at + offset;
        let Some(scroll) = scroll else {
            renderer.fill_paragraph(&self.paragraph, position, self.color, clip);
            return;
        };
        // Iced 0.14 比较段落时只比较排版尺寸。平移消息窗口后，等宽的不同
        // 消息会占据同一位置。直接绘制字形缓冲区，让渲染器更新这块文字。
        let bounds = Rectangle::new(position, self.paragraph.min_bounds()).expand(1.);
        if let Some(visible) = bounds.intersection(&clip) {
            let buffer = self
                .buffer
                .get_or_init(|| Arc::new(self.paragraph.buffer().clone()));
            renderer.fill_raw(Raw {
                buffer: Arc::downgrade(buffer),
                position,
                color: self.color,
                clip_bounds: visible - Vector::new(0., scroll),
            });
        }
    }
}

struct Face {
    bounds: Rectangle,
    radius: Radius,
    color: Color,
    border: Option<(Color, f32)>,
}

impl Face {
    fn draw(&self, renderer: &mut Renderer, offset: Vector) {
        let mut border = border::rounded(self.radius);
        if let Some((color, width)) = self.border {
            border = border.color(color).width(width);
        }
        renderer.fill_quad(
            Quad {
                bounds: self.bounds + offset,
                border,
                ..Default::default()
            },
            self.color,
        );
    }
}

/// 一行消息中所有要画的内容，坐标以这一行的左上角为原点。
/// 渲染器总是先画色块，再画图形、图片，最后画文字。
#[derive(Default)]
pub struct Scene {
    faces: Vec<Face>,
    shapes: Vec<Shape>,
    images: Vec<(Handle, Rectangle)>,
    labels: Vec<Label>,
    /// 盖在图片上的标签。
    badge: Option<(Face, Label)>,
    geometry: Cache<Renderer>,
}

impl Scene {
    pub fn face(&mut self, bounds: Rectangle, radius: impl Into<Radius>, color: Color) {
        self.faces.push(Face {
            bounds,
            radius: radius.into(),
            color,
            border: None,
        });
    }

    pub fn outline(&mut self, bounds: Rectangle, color: Color) {
        self.faces.push(Face {
            bounds,
            radius: 0.0.into(),
            color: Color::TRANSPARENT,
            border: Some((color, 1.)),
        });
    }

    pub fn shape(&mut self, shape: Shape) {
        self.shapes.push(shape);
    }

    pub fn image(&mut self, handle: Handle, bounds: Rectangle) {
        self.images.push((handle, bounds));
    }

    pub fn paragraph(&mut self, paragraph: Paragraph, at: Point, color: Color) {
        let at = at - Vector::new(0., lift(&paragraph));
        self.labels.push(Label {
            buffer: OnceCell::new(),
            paragraph,
            at,
            color,
        });
    }

    pub fn badge(&mut self, bounds: Rectangle, fill: Color, paragraph: Paragraph, color: Color) {
        let size = paragraph.min_bounds();
        let at = Point::new(
            bounds.center_x() - size.width / 2.,
            bounds.center_y() - size.height / 2.,
        );
        self.badge = Some((
            Face {
                bounds,
                radius: (bounds.height / 2.).into(),
                color: fill,
                border: None,
            },
            Label {
                buffer: OnceCell::new(),
                paragraph,
                at,
                color,
            },
        ));
    }

    /// 头像，没有图片时画出名称的首字。
    pub fn avatar(
        &mut self,
        kit: Kit,
        bounds: Rectangle,
        name: &str,
        picture: Option<Handle>,
        text_size: f32,
    ) {
        let radius = &kit.metrics().radius;
        let corner = bounds.width * f32::from(radius.avatar_percent) / 100.;
        let border = (radius.avatar_frame > 0).then(|| {
            (
                rgb(kit.colors().avatar_frame),
                f32::from(radius.avatar_frame),
            )
        });
        let color = if picture.is_some() {
            Color::TRANSPARENT
        } else {
            rgb(kit.skin.avatars[chat_theme::avatar_index(name, None)])
        };
        self.faces.push(Face {
            bounds,
            radius: corner.into(),
            color,
            border,
        });
        if let Some(picture) = picture {
            let inset = f32::from(radius.avatar_frame);
            self.image(picture, bounds.shrink(inset));
            return;
        }
        let initial = paragraph(
            &chat_theme::initial(name),
            text_size,
            (text_size * 1.448).round(),
            kit.semibold_font(),
            None,
        );
        self.centered(initial, bounds, rgb(kit.colors().avatar_text));
    }

    pub fn centered(&mut self, paragraph: Paragraph, area: Rectangle, color: Color) {
        let size = paragraph.min_bounds();
        // Qt 居中这个字号时基线低一个像素。
        let drop = if paragraph.size().0 == 13. { 1. } else { 0. };
        let at = Point::new(
            (area.center_x() - size.width / 2.).round(),
            area.y + ((area.height - size.height) / 2.).round() + drop,
        );
        self.paragraph(paragraph, at, color);
    }

    pub fn draw(
        &self,
        renderer: &mut Renderer,
        bounds: Rectangle,
        clip: Rectangle,
        scroll: Option<f32>,
    ) {
        let offset = bounds.position() - Point::ORIGIN;
        for face in &self.faces {
            face.draw(renderer, offset);
        }
        if !self.shapes.is_empty() {
            let geometry = self.geometry.draw(renderer, bounds.size(), |frame| {
                for shape in &self.shapes {
                    shape.draw(frame);
                }
            });
            renderer.with_translation(offset, |renderer| renderer.draw_geometry(geometry));
        }
        for (handle, area) in &self.images {
            renderer.draw_image(image::Image::new(handle.clone()), *area + offset, clip);
        }
        for label in &self.labels {
            label.draw(renderer, offset, clip, scroll);
        }
        if let Some((face, label)) = &self.badge {
            renderer.with_layer(face.bounds + offset, |renderer| {
                face.draw(renderer, offset);
                label.draw(renderer, offset, clip, scroll);
            });
        }
    }
}

/// 按主题字号排版的单行或多行文字。
#[derive(Clone, Copy)]
pub struct Style {
    pub kit: Kit,
    pub size: Size,
    pub semibold: bool,
}

impl Style {
    pub fn new(kit: Kit, size: Size) -> Self {
        Self {
            kit,
            size,
            semibold: false,
        }
    }

    pub fn semibold(kit: Kit, size: Size) -> Self {
        Self {
            kit,
            size,
            semibold: true,
        }
    }

    fn font(self) -> iced::Font {
        if self.semibold {
            self.kit.semibold_font()
        } else {
            self.kit.regular_font()
        }
    }

    pub fn height(self) -> f32 {
        self.kit.line(self.size)
    }

    pub fn line(self, content: &str) -> Paragraph {
        paragraph(
            content,
            self.kit.px(self.size),
            self.height(),
            self.font(),
            None,
        )
    }

    pub fn wrapped(self, content: &str, width: f32) -> Paragraph {
        paragraph(
            content,
            self.kit.px(self.size),
            Kit::wrapped_line(self.kit.px(self.size)),
            self.font(),
            Some(width),
        )
    }

    pub fn elided(self, content: &str, width: f32) -> Paragraph {
        self.line(&self.kit.elide(content, self.size, self.font(), width))
    }

    /// 省略中间，保留文件名的开头和扩展名。
    pub fn elided_middle(self, content: &str, width: f32) -> Paragraph {
        let whole = self.line(content);
        if whole.min_width() <= width {
            return whole;
        }
        let parts: Vec<&str> = content.graphemes(true).collect();
        let shortened = |kept: usize| {
            let head = kept.div_ceil(2);
            let tail = parts.len() - kept / 2;
            self.line(&format!(
                "{}…{}",
                parts[..head].concat(),
                parts[tail..].concat()
            ))
        };
        let (mut low, mut high) = (0, parts.len());
        while low + 1 < high {
            let middle = (low + high) / 2;
            if shortened(middle).min_width() <= width {
                low = middle;
            } else {
                high = middle;
            }
        }
        shortened(low)
    }
}

pub fn width(paragraph: &Paragraph) -> f32 {
    paragraph.min_width().ceil()
}

pub fn height(paragraph: &Paragraph) -> f32 {
    paragraph.min_height()
}

pub fn tint(color: Rgb, alpha: f32) -> Color {
    rgb(color).scale_alpha(alpha)
}

pub fn area(x: f32, y: f32, width: f32, height: f32) -> Rectangle {
    Rectangle {
        x,
        y,
        width,
        height,
    }
}
