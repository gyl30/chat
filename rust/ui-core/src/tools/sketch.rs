use super::media;
use chat_ui_media::annotation::{Brush, Drag, Point, Tool};
use image::{
    ImageEncoder, RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};

const MAX_POINTS: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sketch {
    width: u32,
    height: u32,
    brush: Brush,
    scale: f32,
}

pub(super) fn valid_points(points: &[[f32; 2]]) -> bool {
    (1..=MAX_POINTS).contains(&points.len()) && points.iter().flatten().all(|x| x.is_finite())
}

impl Sketch {
    pub(super) fn new(width: u32, height: u32, brush: Brush, source_width: f32) -> Self {
        Self {
            width,
            height,
            brush,
            scale: width as f32 / source_width,
        }
    }

    fn draw(&self, points: &[[f32; 2]]) -> Option<RgbaImage> {
        if points.len() < 2 || !valid_points(points) || self.brush.tool == Tool::Text {
            return None;
        }
        let point = |[x, y]: [f32; 2]| {
            Point::from_xy(
                x.clamp(0., self.width as f32),
                y.clamp(0., self.height as f32),
            )
        };
        let mut drag = Drag::new(point(points[0]));
        for &p in &points[1..] {
            drag.extend(point(p), self.brush.tool);
        }
        let mut layer = RgbaImage::new(self.width, self.height);
        self.brush.preview(&drag, self.scale, &mut layer);
        Some(layer)
    }

    pub fn pixels(&self, points: &[[f32; 2]]) -> Option<(u32, u32, Vec<u8>)> {
        let layer = self.draw(points)?;
        Some((self.width, self.height, layer.into_raw()))
    }

    pub fn uri(&self, points: &[[f32; 2]]) -> String {
        let Some(layer) = self.draw(points) else {
            return String::new();
        };
        let mut bytes = Vec::new();
        let encoder =
            PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::NoFilter);
        if encoder
            .write_image(
                &layer,
                self.width,
                self.height,
                image::ExtendedColorType::Rgba8,
            )
            .is_err()
        {
            return String::new();
        }
        media::image_uri(&bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chat_ui_media::annotation::COLORS;

    #[test]
    fn overlay_is_transparent_except_for_the_current_drag() {
        let brush = Brush {
            tool: Tool::Select,
            color: COLORS[0].1,
            size: 1,
        };
        let preview = Sketch::new(100, 70, brush, 200.);
        let points = [[1000., 50.], [10., 10.]];
        let image = preview.draw(&points).unwrap();
        assert_eq!(image[(50, 10)].0, brush.color);
        assert_eq!(image[(50, 20)].0, [0; 4]);
        assert_eq!(image[(50, 50)].0, brush.color);
        let (_, _, pixels) = super::media::image_pixels(&preview.uri(&points)).unwrap();
        assert_eq!(pixels, image.into_raw());
        assert!(preview.draw(&[[0., 0.], [f32::NAN, 0.]]).is_none());
        let pen = Sketch::new(
            100,
            70,
            Brush {
                tool: Tool::Pen,
                ..brush
            },
            200.,
        );
        let line = pen.draw(&[[5., 5.], [10., 50.], [80., 50.]]).unwrap();
        assert_eq!(line[(30, 50)].0, brush.color);
        assert_eq!(line[(30, 20)].0, [0; 4]);
    }
}
