use super::*;
use chat_client::Transfer;
use image::{DynamicImage, ImageFormat, RgbaImage, imageops};
use std::io::Cursor;

const WIDTH: u32 = 480;
const HEIGHT: u32 = 320;

#[derive(Clone)]
pub(super) struct Preview {
    original: Arc<RgbaImage>,
    scale: f64,
    center: [f64; 2],
}

impl Preview {
    pub(super) fn new(image: DynamicImage) -> Self {
        let mut view = Self {
            center: [image.width() as f64 / 2., image.height() as f64 / 2.],
            original: Arc::new(image.into_rgba8()),
            scale: 1.,
        };
        view.scale = view.fit();
        view
    }

    pub(super) async fn load(
        transfer: Arc<Transfer>,
        room: i64,
        message: i64,
        item: Option<i64>,
    ) -> Result<(Self, Vec<u8>), String> {
        let dir = tempfile::tempdir().map_err(|_| "无法创建预览目录")?;
        let path = dir.path().join("image");
        transfer
            .download_item(room, message, item, &path, 32 * 1024 * 1024)
            .await?;
        let view = Self::new(chat_ui_media::decode_picture(&path)?);
        let png = view.render()?;
        Ok((view, png))
    }

    fn fit(&self) -> f64 {
        (WIDTH as f64 / self.original.width() as f64)
            .min(HEIGHT as f64 / self.original.height() as f64)
            .min(1.)
    }

    // 中心点始终用原图坐标表示，拖到边缘后反向拖动应立刻生效。
    fn viewport(&self) -> [u32; 4] {
        let axis = |center: f64, length: u32, limit: u32| {
            let visible = ((limit as f64 / self.scale).round() as u32).clamp(1, length);
            let origin = (center - visible as f64 / 2.).round() as u32;
            (origin.min(length - visible), visible)
        };
        let (x, w) = axis(self.center[0], self.original.width(), WIDTH);
        let (y, h) = axis(self.center[1], self.original.height(), HEIGHT);
        [x, y, w, h]
    }

    fn adjusted(&self, scale: f64, delta: [f64; 2]) -> Self {
        let mut next = self.clone();
        next.scale = scale.clamp(self.fit(), 8.);
        for (coordinate, drag) in next.center.iter_mut().zip(delta) {
            *coordinate -= drag / self.scale;
        }
        let [x, y, w, h] = next.viewport();
        next.center = [x as f64 + w as f64 / 2., y as f64 + h as f64 / 2.];
        next
    }

    pub(super) fn zoom(&self, zoom_in: bool) -> Self {
        self.adjusted(self.scale * if zoom_in { 1.25 } else { 0.8 }, [0.; 2])
    }

    pub(super) fn render(&self) -> Result<Vec<u8>, String> {
        let [x, y, w, h] = self.viewport();
        let crop = imageops::crop_imm(&*self.original, x, y, w, h);
        let size = |n: u32, max| ((n as f64 * self.scale).round() as u32).clamp(1, max);
        let (width, height) = (size(w, WIDTH), size(h, HEIGHT));
        let frame = if self.scale < 1. {
            imageops::thumbnail(&*crop, width, height)
        } else {
            imageops::resize(&*crop, width, height, imageops::FilterType::Nearest)
        };
        let mut png = Cursor::new(Vec::new());
        frame
            .write_to(&mut png, ImageFormat::Png)
            .map_err(|_| "无法生成预览")?;
        Ok(png.into_inner())
    }

    pub(super) fn page(self, png: Vec<u8>) -> Page {
        let mut page = Page::new(format!("图片预览 · {:.1}%", self.scale * 100.));
        page.view.zoomable = true;
        page.row(
            ToolKind::Canvas,
            "滚轮缩放，拖动平移",
            media::image_uri(&png),
            None,
        );
        let view = self.clone();
        page.stroke = Some(Arc::new(move |chat, _, points| {
            if !sketch::valid_points(&points) || points.len() < 2 {
                return;
            }
            let [x, y] = points[0];
            let [end_x, end_y] = points[points.len() - 1];
            let delta = [end_x as f64 - x as f64, end_y as f64 - y as f64];
            chat.refresh_picture(view.adjusted(view.scale, delta));
        }));
        for (label, scale) in [
            ("适应窗口", self.fit()),
            ("实际大小", 1.),
            ("放大", self.scale * 1.25),
            ("缩小", self.scale * 0.8),
        ] {
            let view = self.clone();
            page.button(label, "", move |chat, _| {
                chat.refresh_picture(view.adjusted(scale, [0.; 2]));
            });
        }
        page.kind = PageKind::Picture(self);
        page
    }
}

impl Chat {
    pub(crate) fn view_picture(&mut self, message: i64) {
        let mut page = Page::new("图片预览");
        page.note("正在加载图片…", "");
        self.show_tool(page);
        let room = self.state.active;
        self.media_task(
            false,
            move |t| Preview::load(t, room, message, None),
            |chat, (view, png)| chat.replace_tool(view.page(png)),
        );
    }

    pub(super) fn refresh_picture(&mut self, view: Preview) {
        if let Some(PageKind::Picture(old)) = self.tools.history.last().map(|page| &page.kind)
            && old.scale == view.scale
            && old.viewport() == view.viewport()
        {
            return;
        }
        self.media_task(
            false,
            move |_| async move {
                let png = view.render()?;
                Ok((view, png))
            },
            |chat, (view, png)| chat.replace_tool(view.page(png)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_zoom_pan_and_reverse_preserve_original_pixels_and_bounds() {
        let mut pixels = RgbaImage::new(960, 640);
        pixels.put_pixel(480, 320, image::Rgba([12, 34, 56, 255]));
        let fit = Preview::new(DynamicImage::ImageRgba8(pixels));
        assert_eq!(fit.viewport(), [0, 0, 960, 640]);
        assert_eq!(fit.zoom(false).scale, 0.5);
        let actual = fit.adjusted(1., [0.; 2]);
        assert_eq!(actual.viewport(), [240, 160, 480, 320]);
        let (w, h, rgba) = image_pixels(&media::image_uri(&actual.render().unwrap())).unwrap();
        assert_eq!((w, h), (480, 320));
        let i = (160 * 480 + 240) * 4;
        assert_eq!(&rgba[i..i + 4], &[12, 34, 56, 255]);
        let edge = actual.adjusted(1., [-990., 990.]);
        assert_eq!(edge.viewport(), [480, 0, 480, 320]);
        assert_eq!(edge.adjusted(1., [1., -1.]).viewport(), [479, 1, 480, 320]);
        assert_eq!(edge.adjusted(fit.fit(), [0.; 2]).viewport(), fit.viewport());
    }
}
