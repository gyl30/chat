use super::{ARROW_ANGLE, Annotation, Area, COLORS, Line, Point, Shape, Tool};
use cosmic_text::{Attrs, Buffer, FontSystem, Metrics, Shaping, SwashCache, Wrap};
use image::{Rgba, RgbaImage, imageops};
use std::sync::{LazyLock, Mutex, PoisonError};
use tiny_skia::{FillRule, LineCap, LineJoin, Mask, Path, PathBuilder, Rect, Stroke, Transform};

static FONTS: LazyLock<Mutex<FontSystem>> = LazyLock::new(|| Mutex::new(FontSystem::new()));

/// 排成一行，交给 `then` 使用。
pub fn layout<T>(
    text: &str,
    pixels: f32,
    then: impl FnOnce((&mut FontSystem, &mut Buffer), Line) -> T,
) -> T {
    let mut fonts = FONTS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut buffer = Buffer::new(&mut fonts, Metrics::new(pixels, pixels * 1.3));
    buffer.set_wrap(&mut fonts, Wrap::None);
    buffer.set_size(&mut fonts, None, None);
    buffer.set_text(&mut fonts, text, &Attrs::new(), Shaping::Advanced, None);
    let line = buffer
        .line_layout(&mut fonts, 0)
        .and_then(|lines| lines.first())
        .map_or_else(Line::default, |line| Line {
            ascent: line.max_ascent,
            descent: line.max_descent,
            width: line.w,
        });
    then((&mut fonts, &mut buffer), line)
}

/// 待画入的图片，`origin` 是它的左上角在截图中的像素位置。
struct Canvas<'a> {
    image: &'a mut RgbaImage,
    origin: Point,
    ratio: f32,
    color: [u8; 3],
}

impl Canvas<'_> {
    fn blend(&mut self, x: i32, y: i32, alpha: u8) {
        if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y))
            && let Some(pixel) = self.image.get_pixel_mut_checked(x, y)
        {
            let [r, g, b] = self.color;
            if pixel[3] < 255 {
                image::Pixel::blend(pixel, &Rgba([r, g, b, alpha]));
                return;
            }
            // 截图不透明，直接混合可以避免浮点误差让结果略微透明。
            for (old, new) in pixel.0.iter_mut().zip(self.color) {
                let mixed =
                    u32::from(new) * u32::from(alpha) + u32::from(*old) * (255 - u32::from(alpha));
                *old = ((mixed + 127) / 255) as u8;
            }
        }
    }

    // tiny-skia 的 Pixmap 要求预乘透明度，这里的图片都是非预乘 RGBA，因此只用它生成蒙版。
    fn fill(&mut self, path: &Path) {
        let transform = Transform::from_scale(self.ratio, self.ratio)
            .post_translate(-self.origin.x, -self.origin.y);
        let Some(path) = path.clone().transform(transform) else {
            return;
        };
        let bounds = tiny_skia::IntRect::from_xywh(0, 0, self.image.width(), self.image.height());
        let Some(rect) = bounds.and_then(|b| path.bounds().round_out()?.intersect(&b)) else {
            return;
        };
        let Some(mut mask) = Mask::new(rect.width(), rect.height()) else {
            return;
        };
        let shift = Transform::from_translate(-(rect.x() as f32), -(rect.y() as f32));
        mask.fill_path(&path, FillRule::Winding, true, shift);
        for (i, &coverage) in mask.data().iter().enumerate() {
            if coverage > 0 {
                let i = i as u32;
                self.blend(
                    rect.x() + (i % rect.width()) as i32,
                    rect.y() + (i / rect.width()) as i32,
                    coverage,
                );
            }
        }
    }

    fn stroke(&mut self, path: Option<Path>, width: f32, cap: LineCap, join: LineJoin) {
        let stroke = Stroke {
            width,
            line_cap: cap,
            line_join: join,
            ..Stroke::default()
        };
        if let Some(outline) = path.and_then(|path| path.stroke(&stroke, self.ratio)) {
            self.fill(&outline);
        }
    }

    fn mosaic(&mut self, area: Area, source: &RgbaImage, size: usize) {
        let area = area.pixels(1., (u32::MAX, u32::MAX));
        let area = area.pixels(self.ratio, source.dimensions());
        if area.is_empty() {
            return;
        }
        let [x, y, w, h] = [area.x, area.y, area.width, area.height].map(|v| v as u32);
        let block = (((6 + size * 4) as f32 * self.ratio) as u32).max(1);
        let region = imageops::crop_imm(source, x, y, w, h);
        let small = imageops::thumbnail(&*region, (w / block).max(1), (h / block).max(1));
        let (left, top) = (self.origin.x as i64, self.origin.y as i64);
        for j in 0..h {
            for i in 0..w {
                let cell =
                    |at, all, cells| (u64::from(at) * u64::from(cells) / u64::from(all)) as u32;
                let pixel = small.get_pixel(cell(i, w, small.width()), cell(j, h, small.height()));
                let (x, y) = (i64::from(x + i) - left, i64::from(y + j) - top);
                if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y))
                    && let Some(target) = self.image.get_pixel_mut_checked(x, y)
                {
                    *target = *pixel;
                }
            }
        }
    }

    fn text(&mut self, text: &str, pixels: f32, baseline: Point) {
        let (ratio, origin) = (self.ratio, self.origin);
        layout(text, pixels * ratio, |(fonts, buffer), _| {
            let line = buffer.layout_runs().next().map_or(0., |run| run.line_y);
            let left = (baseline.x * ratio - origin.x).round() as i32;
            let top = (baseline.y * ratio - origin.y - line).round() as i32;
            let ink = cosmic_text::Color::rgb(0, 0, 0);
            buffer.draw(fonts, &mut SwashCache::new(), ink, |x, y, _, _, ink| {
                self.blend(left + x, top + y, ink.a());
            });
        });
    }
}

fn line(points: &[Point]) -> Option<Path> {
    let mut path = PathBuilder::new();
    let (first, rest) = points.split_first()?;
    path.move_to(first.x, first.y);
    for p in rest {
        path.line_to(p.x, p.y);
    }
    path.finish()
}

impl Annotation {
    fn paint(&self, image: &mut RgbaImage, origin: Point, source: &RgbaImage, ratio: f32) {
        let mut canvas = Canvas {
            image,
            origin,
            ratio,
            color: COLORS[self.style.color],
        };
        let width = self.style.stroke();
        let area = self.bounds();
        let rect = Rect::from_xywh(area.x, area.y, area.width, area.height);
        match &self.shape {
            Shape::Span(Tool::Ellipse, ..) => canvas.stroke(
                rect.and_then(PathBuilder::from_oval),
                width,
                LineCap::Square,
                LineJoin::Miter,
            ),
            Shape::Span(Tool::Mosaic, ..) => canvas.mosaic(area, source, self.style.size),
            Shape::Span(Tool::Arrow, a, b) => {
                let length = a.distance(*b);
                let head = (10. + width * 3.).min(length * 0.6);
                let angle = (a.y - b.y).atan2(a.x - b.x);
                let from_tip = |angle: f32, by: f32| {
                    Point::from_xy(b.x + angle.cos() * by, b.y + angle.sin() * by)
                };
                let shaft = from_tip(angle, head * ARROW_ANGLE.cos() * 0.8);
                canvas.stroke(line(&[*a, shaft]), width, LineCap::Round, LineJoin::Round);
                let tip = [
                    *b,
                    from_tip(angle + ARROW_ANGLE, head),
                    from_tip(angle - ARROW_ANGLE, head),
                    *b,
                ];
                if let Some(tip) = line(&tip) {
                    canvas.fill(&tip);
                }
            }
            Shape::Span(..) => canvas.stroke(
                rect.map(PathBuilder::from_rect),
                width,
                LineCap::Square,
                LineJoin::Miter,
            ),
            Shape::Pen(points) => {
                canvas.stroke(line(points), width, LineCap::Round, LineJoin::Round);
            }
            Shape::Text(label) => canvas.text(&label.text, label.pixels, label.baseline),
        }
    }

    /// 单独画成一张透明底的图片，并返回它在截图中的像素区域。
    pub fn picture(&self, source: &RgbaImage, ratio: f32) -> (RgbaImage, Area) {
        let margin = match &self.shape {
            Shape::Text(label) => label.pixels,
            _ => 12. + self.style.stroke() * 3.,
        };
        let area = self
            .bounds()
            .grow(margin)
            .pixels(ratio, source.dimensions());
        let mut image = RgbaImage::new(area.width as u32, area.height as u32);
        self.paint(&mut image, Point::from_xy(area.x, area.y), source, ratio);
        (image, area)
    }
}

/// 截图的选中部分加上标注。
pub fn render<'a>(
    source: &RgbaImage,
    ratio: f32,
    selection: Area,
    annotations: impl Iterator<Item = &'a Annotation>,
) -> RgbaImage {
    let area = selection.pixels(ratio, source.dimensions());
    let [x, y, w, h] = [area.x, area.y, area.width, area.height].map(|v| v as u32);
    let mut image = imageops::crop_imm(source, x, y, w, h).to_image();
    for item in annotations {
        item.paint(&mut image, Point::from_xy(area.x, area.y), source, ratio);
    }
    image
}

#[cfg(test)]
mod tests {
    use super::super::Style;
    use super::*;

    fn pattern() -> RgbaImage {
        RgbaImage::from_fn(200, 160, |x, y| Rgba([x as u8, y as u8, 0, 255]))
    }

    #[test]
    fn export_keeps_source_pixels_and_paints_only_the_annotation() {
        let source = pattern();
        let selection = Area::new(10., 5., 60., 40.);
        for tool in [
            Tool::Rectangle,
            Tool::Ellipse,
            Tool::Arrow,
            Tool::Pen,
            Tool::Mosaic,
        ] {
            let mut item = Annotation::draw(tool, Style::default(), Point::from_xy(20., 15.));
            item.drag_to(Point::from_xy(50., 38.));
            let plain = render(&source, 2., selection, std::iter::empty());
            assert_eq!(plain.dimensions(), (120, 80));
            assert_eq!(plain[(0, 0)], Rgba([20, 10, 0, 255]));
            let marked = render(&source, 2., selection, std::iter::once(&item));
            assert_eq!(marked[(0, 0)], plain[(0, 0)]);
            assert_ne!(marked, plain, "{tool:?}");
            assert!(marked.pixels().all(|p| p[3] == 255));
        }
    }

    #[test]
    fn separate_pictures_have_straight_alpha_and_stay_inside_the_screen() {
        let mut item = Annotation::draw(Tool::Pen, Style::default(), Point::from_xy(-20., -20.));
        item.drag_to(Point::from_xy(60., 50.));
        let (image, area) = item.picture(&pattern(), 1.);
        assert_eq!((area.x, area.y), (0., 0.));
        assert!(image.pixels().any(|p| p[3] > 0 && p[3] < 255));
        assert!(image.pixels().all(|p| p[3] == 0 || p[0] >= 0xf4));
    }
}
