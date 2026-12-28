//! 截图和粘贴图片共用原图像素坐标。裁剪仅改变导出区域，不破坏原图。
mod export;
use cosmic_text::FontSystem;
pub use export::save;
use image::{Pixel, Rgba, RgbaImage, imageops};
use tiny_skia::{FillRule, LineCap, LineJoin, Mask, Path, PathBuilder, Rect, Stroke, Transform};

use std::sync::{Arc, Mutex, OnceLock};
pub use tiny_skia::Point;
type Color = [u8; 4];

pub const COLORS: [(&str, [u8; 4]); 8] = [
    ("红", [245, 34, 45, 255]),
    ("橙", [250, 140, 22, 255]),
    ("黄", [250, 219, 20, 255]),
    ("绿", [82, 196, 26, 255]),
    ("蓝", [22, 119, 255, 255]),
    ("紫", [114, 46, 209, 255]),
    ("黑", [0, 0, 0, 255]),
    ("白", [255, 255, 255, 255]),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Rectangle,
    Ellipse,
    Arrow,
    Pen,
    Mosaic,
    Text,
}

pub const TOOLS: [(Tool, &str); 7] = [
    (Tool::Select, "框选"),
    (Tool::Rectangle, "矩形"),
    (Tool::Ellipse, "椭圆"),
    (Tool::Arrow, "箭头"),
    (Tool::Pen, "画笔"),
    (Tool::Mosaic, "马赛克"),
    (Tool::Text, "文字"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub struct Drag {
    pub start: Point,
    pub end: Point,
    points: Vec<Point>,
}

impl Drag {
    pub fn new(start: Point) -> Self {
        Self {
            start,
            end: start,
            points: vec![],
        }
    }

    pub fn extend(&mut self, point: Point, tool: Tool) {
        if tool == Tool::Pen && point != self.end {
            self.points.push(self.end);
        }
        self.end = point;
    }

    pub fn area(&self) -> Area {
        let a = self.start;
        let b = self.end;
        Area {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            width: (a.x - b.x).abs(),
            height: (a.y - b.y).abs(),
        }
    }

    pub fn path(&self, tool: Tool, width: f32) -> Option<Path> {
        let a = self.start;
        let b = self.end;
        let mut builder = PathBuilder::new();
        builder.move_to(a.x, a.y);
        match tool {
            Tool::Rectangle | Tool::Ellipse => {
                let area = self.area();
                let rect = Rect::from_xywh(area.x, area.y, area.width, area.height)?;
                return if tool == Tool::Rectangle {
                    Some(PathBuilder::from_rect(rect))
                } else {
                    PathBuilder::from_oval(rect)
                };
            }
            Tool::Pen => {
                for p in &self.points {
                    builder.line_to(p.x, p.y);
                }
                builder.line_to(b.x, b.y);
            }
            Tool::Arrow => {
                let length = a.distance(b);
                if length == 0. {
                    return None;
                }
                builder.line_to(b.x, b.y);
                let mut tail = a - b;
                tail.scale((width * 4.).min(length * 0.6) / length);
                for sign in [-0.5, 0.5] {
                    builder.move_to(b.x, b.y);
                    builder.line_to(b.x + tail.x - sign * tail.y, b.y + tail.y + sign * tail.x);
                }
            }
            _ => return None,
        }
        builder.finish()
    }
}

enum Edit {
    Crop(Area),
    Shape(Path, Color, f32),
    Mosaic(Area, u32),
    Text(Point, String, Color, f32),
}

impl Edit {
    fn paint(&self, image: &mut RgbaImage) {
        match self {
            Self::Crop(_) => {}
            Self::Shape(path, color, width) => {
                let [r, g, b, a] = *color;
                let stroke = Stroke {
                    width: *width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                // tiny-skia 的 Pixmap 要求预乘透明度，粘贴图片保留非预乘 RGBA。
                let Some(shape) = path.stroke(&stroke, 1.) else {
                    return;
                };
                let Some(bounds) =
                    tiny_skia::IntRect::from_xywh(0, 0, image.width(), image.height())
                else {
                    return;
                };
                let Some(rect) = shape
                    .bounds()
                    .round_out()
                    .and_then(|rect| rect.intersect(&bounds))
                else {
                    return;
                };
                let Some(mut mask) = Mask::new(rect.width(), rect.height()) else {
                    return;
                };
                mask.fill_path(
                    &shape,
                    FillRule::Winding,
                    true,
                    Transform::from_translate(-(rect.x() as f32), -(rect.y() as f32)),
                );
                for (i, &coverage) in mask.data().iter().enumerate() {
                    if coverage == 0 {
                        continue;
                    }
                    let x = (rect.x() + (i as u32 % rect.width()) as i32) as u32;
                    let y = (rect.y() + (i as u32 / rect.width()) as i32) as u32;
                    if let Some(pixel) = image.get_pixel_mut_checked(x, y) {
                        let alpha = (u16::from(a) * u16::from(coverage) / 255) as u8;
                        pixel.blend(&Rgba([r, g, b, alpha]));
                    }
                }
            }
            Self::Mosaic(area, block) => {
                let (x, y) = (area.x as u32, area.y as u32);
                let w = (area.width as u32).min(image.width().saturating_sub(x));
                let h = (area.height as u32).min(image.height().saturating_sub(y));
                if w == 0 || h == 0 {
                    return;
                }
                let region = imageops::crop_imm(image, x, y, w, h);
                let small = imageops::thumbnail(&*region, (w / block).max(1), (h / block).max(1));
                for j in 0..h {
                    for i in 0..w {
                        let sx = (u64::from(i) * u64::from(small.width()) / u64::from(w)) as u32;
                        let sy = (u64::from(j) * u64::from(small.height()) / u64::from(h)) as u32;
                        let pixel = small.get_pixel(sx, sy);
                        image.put_pixel(x + i, y + j, *pixel);
                    }
                }
            }
            Self::Text(point, text, color, size) => paint_text(image, *point, text, *color, *size),
        }
    }
}

fn paint_text(image: &mut RgbaImage, point: Point, text: &str, color: Color, size: f32) {
    use cosmic_text::{Attrs, Buffer, Metrics, Shaping, SwashCache};
    static FONTS: OnceLock<Mutex<FontSystem>> = OnceLock::new();
    let Ok(mut fonts) = FONTS.get_or_init(|| Mutex::new(FontSystem::new())).lock() else {
        return;
    };
    let fonts = &mut *fonts;
    let mut buffer = Buffer::new(fonts, Metrics::new(size, size * 1.3));
    buffer.set_size(
        fonts,
        Some(image.width() as f32 - point.x),
        Some(image.height() as f32 - point.y),
    );
    buffer.set_text(fonts, text, &Attrs::new(), Shaping::Advanced, None);
    let [r, g, b, _] = color;
    buffer.draw(
        fonts,
        &mut SwashCache::new(),
        cosmic_text::Color::rgb(r, g, b),
        |x, y, _, _, ink| {
            let x = (point.x as i32 + x) as u32;
            let y = (point.y as i32 + y) as u32;
            if let Some(pixel) = image.get_pixel_mut_checked(x, y) {
                pixel.blend(&Rgba([ink.r(), ink.g(), ink.b(), ink.a()]));
            }
        },
    );
}

#[derive(Default, Clone)]
pub struct History {
    edits: Vec<Arc<Edit>>,
    redo: Vec<Arc<Edit>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub tool: Tool,
    pub size: u8,
    pub color: Color,
}

impl Brush {
    pub fn preview(self, drag: &Drag, scale: f32, layer: &mut RgbaImage) {
        let (tool, width) = match self.tool {
            Tool::Select | Tool::Mosaic => (Tool::Rectangle, 2.),
            other => (other, (self.width() * scale).max(1.)),
        };
        if let Some(path) = drag.path(tool, width) {
            Edit::Shape(path, self.color, width).paint(layer);
        }
    }

    pub fn width(self) -> f32 {
        2. + self.size as f32 * 2.
    }
}

impl History {
    pub fn selection(&self) -> Option<Area> {
        self.edits
            .iter()
            .rev()
            .find_map(|edit| match edit.as_ref() {
                Edit::Crop(area) => Some(*area),
                _ => None,
            })
    }

    pub fn can_undo(&self) -> bool {
        !self.edits.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(edit) = self.edits.pop() else {
            return false;
        };
        self.redo.push(edit);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(edit) = self.redo.pop() else {
            return false;
        };
        self.edits.push(edit);
        true
    }

    pub fn commit(&mut self, drag: &Drag, brush: Brush, text: &str) -> Result<(), &'static str> {
        let area = drag.area();
        let edit = match brush.tool {
            Tool::Select | Tool::Mosaic if area.width < 1. || area.height < 1. => {
                return Err("请拖动鼠标框选范围");
            }
            Tool::Select => Edit::Crop(area),
            Tool::Mosaic => Edit::Mosaic(area, 6 + brush.size as u32 * 4),
            Tool::Text if text.trim().is_empty() => return Err("先输入文字，再点击图片放置"),
            Tool::Text => Edit::Text(
                drag.start,
                text.chars().take(512).collect(),
                brush.color,
                16. + brush.size as f32 * 6.,
            ),
            tool => Edit::Shape(
                drag.path(tool, brush.width()).ok_or("请拖动鼠标绘制")?,
                brush.color,
                brush.width(),
            ),
        };
        self.edits.push(Arc::new(edit));
        self.redo.clear();
        Ok(())
    }

    pub fn paint_last(&self, image: &mut RgbaImage) {
        if let Some(edit) = self.edits.last() {
            edit.paint(image);
        }
    }

    pub fn paint_all(&self, image: &mut RgbaImage) {
        for edit in &self.edits {
            edit.paint(image);
        }
    }

    pub fn export(
        &self,
        image: &(impl image::GenericImageView<Pixel = Rgba<u8>> + 'static),
    ) -> RgbaImage {
        let (x, y, w, h) = match self.selection() {
            Some(a) => (a.x as u32, a.y as u32, a.width as u32, a.height as u32),
            None => (0, 0, image.width(), image.height()),
        };
        imageops::crop_imm(image, x, y, w, h).to_image()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antialiased_strokes_keep_straight_alpha() {
        let mut pixels = RgbaImage::new(30, 30);
        let mut ink = History::default();
        let mut drag = Drag::new(Point::from_xy(0., 0.));
        drag.extend(Point::from_xy(30., 30.), Tool::Pen);
        ink.commit(
            &drag,
            Brush {
                tool: Tool::Pen,
                size: 1,
                color: [255, 0, 0, 255],
            },
            "",
        )
        .unwrap();
        ink.paint_all(&mut pixels);
        assert!(pixels.pixels().any(|p| p[3] > 0 && p[3] < 255));
        assert!(pixels.pixels().all(|p| p[3] == 0 || p[0] >= 254));
    }
}
