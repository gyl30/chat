//! 聊天气泡中的图片。服务端不提供缩略图，由客户端读取原图后缩小。
use crate::picture_files::PictureFiles;
use chat_client::Transfer;
use image::{DynamicImage, ImageFormat, RgbaImage, imageops};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
};

/// 气泡中图片框的逻辑尺寸。加载前后占位相同，历史消息不会跳动。
pub const SIZE: [u16; 2] = [320, 240];
/// 不自动下载超过此大小的原图。
const AUTO_LIMIT: u64 = 8 * 1024 * 1024;

const PIXELS: [u32; 2] = [SIZE[0] as u32 * 2, SIZE[1] as u32 * 2];
const CACHED: usize = 64;
const CONCURRENT: usize = 3;
const NEARBY: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Loading,
    Ready,
    /// 原图过大，由用户决定是否打开。
    Large,
    /// 已下载但无法解码，重试没有意义，打开后说明原因。
    Unreadable,
    Failed,
}

impl Status {
    /// 图片框中的说明，图片就绪时为空。
    pub fn hint(self) -> &'static str {
        match self {
            Self::Loading => "正在加载图片…",
            Self::Ready => "",
            Self::Large | Self::Unreadable => "图片无法预览；可下载原文件。",
            Self::Failed => "图片加载失败；可下载原文件。",
        }
    }
}

/// 消息中的图片附件，没有图片时为空。
pub fn picture(message: &Value) -> Option<Status> {
    let file = &message["attachment"];
    let shown = message["deleted"] != true
        && matches!(
            file["media_type"].as_str(),
            Some("image/png" | "image/jpeg")
        );
    shown.then(|| {
        if file["size"].as_u64().is_some_and(|size| size > AUTO_LIMIT) {
            Status::Large
        } else {
            Status::Loading
        }
    })
}

/// 保留原图比例，最长边按图片框的两倍像素采样，居中由显示端负责。
pub struct Thumbnail(RgbaImage);

impl Thumbnail {
    pub fn new(image: DynamicImage) -> Self {
        let [width, height] = PIXELS;
        let fit = f64::min(
            width as f64 / image.width() as f64,
            height as f64 / image.height() as f64,
        );
        let scaled = |n: u32, max| ((n as f64 * fit).round() as u32).clamp(1, max);
        let (w, h) = (scaled(image.width(), width), scaled(image.height(), height));
        let image = if fit < 1. {
            image.thumbnail_exact(w, h)
        } else {
            image.resize_exact(w, h, imageops::FilterType::Triangle)
        };
        Self(image.into_rgba8())
    }

    /// 优先读取本机保存的缩略图，没有时下载原图并保存。
    pub async fn load(
        transfer: &Transfer,
        files: &PictureFiles,
        conversation: i64,
        message: i64,
    ) -> Result<Self, Status> {
        let saved = files.clone();
        let saved = tokio::task::spawn_blocking(move || saved.load(conversation, message));
        if let Ok(Some(thumbnail)) = saved.await {
            return Ok(thumbnail);
        }
        let files = files.clone();
        let removals = files.removals(conversation);
        let dir = tempfile::tempdir().map_err(|_| Status::Failed)?;
        let path = dir.path().join("image");
        transfer
            .download_item(conversation, message, None, &path, AUTO_LIMIT)
            .await
            .map_err(|_| Status::Failed)?;
        tokio::task::spawn_blocking(move || {
            let _dir = dir;
            let thumbnail = crate::decode_picture(&path).map(Self::new)?;
            // 无法写入硬盘时仍显示图片，下次重新下载。
            let _ = files.save(conversation, message, &thumbnail, removals);
            Ok::<_, String>(thumbnail)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or(Status::Unreadable)
    }

    pub fn into_pixels(self) -> RgbaImage {
        self.0
    }

    pub(crate) fn png(&self) -> Vec<u8> {
        let mut png = Cursor::new(Vec::new());
        self.0
            .write_to(&mut png, ImageFormat::Png)
            .expect("编码内存中的图片");
        png.into_inner()
    }

    /// 完整解码前检查尺寸。旧版填满透明画布的缓存仍可离线读取。
    pub(crate) fn from_png(png: &[u8]) -> Option<Self> {
        let (width, height) = image::ImageReader::with_format(Cursor::new(png), ImageFormat::Png)
            .into_dimensions()
            .ok()?;
        if !(1..=PIXELS[0]).contains(&width)
            || !(1..=PIXELS[1]).contains(&height)
            || (width != PIXELS[0] && height != PIXELS[1])
        {
            return None;
        }
        let pixels = image::load_from_memory_with_format(png, ImageFormat::Png).ok()?;
        Some(Self(pixels.into_rgba8()))
    }
}

/// 按离可见位置由近及远的顺序列出要加载的消息，先向后再向前。
/// `top` 为首条可见消息的下标，停在末尾时为空。
pub fn nearby(count: usize, top: Option<usize>) -> impl Iterator<Item = usize> {
    const VISIBLE: usize = 30;
    const ABOVE: usize = 4;
    let end = top.map_or(count, |top| (top + VISIBLE).min(count));
    let start = top.unwrap_or(count.saturating_sub(VISIBLE)).min(end);
    let below = start..end;
    // 停在末尾时最后一条最先可见。
    let last_first = top.is_none();
    let ordered = move |i: usize| if last_first { start + end - 1 - i } else { i };
    below
        .map(ordered)
        .chain((start.saturating_sub(ABOVE)..start).rev())
}

/// 消息图片的缓存与下载队列。`T` 为界面框架使用的图片类型。
pub struct Thumbnails<T> {
    /// 最近使用的排在最后。
    ready: Vec<(i64, T)>,
    loading: HashSet<i64>,
    /// 未能显示的原因，`Failed` 或 `Unreadable`。
    failed: HashMap<i64, Status>,
}

impl<T> Default for Thumbnails<T> {
    fn default() -> Self {
        Self {
            ready: Vec::new(),
            loading: HashSet::new(),
            failed: HashMap::new(),
        }
    }
}

impl<T> Thumbnails<T> {
    /// 从附近的图片中选出现在开始下载的消息，并登记为加载中。
    pub fn start(&mut self, wanted: impl Iterator<Item = i64>) -> Vec<i64> {
        let mut started = Vec::new();
        for id in wanted.take(NEARBY) {
            if let Some(index) = self.ready.iter().position(|(ready, _)| *ready == id) {
                self.ready[index..].rotate_left(1);
            } else if self.loading.len() < CONCURRENT
                && !self.failed.contains_key(&id)
                && self.loading.insert(id)
            {
                started.push(id);
            }
        }
        started
    }

    pub fn finish(&mut self, message: i64, image: Result<T, Status>) {
        // 下载期间已撤回或断线的图片不再显示。
        if !self.loading.remove(&message) {
            return;
        }
        let image = match image {
            Ok(image) => image,
            Err(reason) => {
                self.failed.insert(message, reason);
                return;
            }
        };
        if self.ready.len() == CACHED {
            self.ready.remove(0);
        }
        self.ready.push((message, image));
    }

    pub fn get(&self, message: i64) -> Option<&T> {
        self.ready
            .iter()
            .find(|(id, _)| *id == message)
            .map(|(_, image)| image)
    }

    pub fn status(&self, message: i64) -> Status {
        if self.get(message).is_some() {
            Status::Ready
        } else {
            self.failed
                .get(&message)
                .copied()
                .unwrap_or(Status::Loading)
        }
    }

    pub fn forget(&mut self, message: i64) {
        self.ready.retain(|(id, _)| *id != message);
        self.loading.remove(&message);
        self.failed.remove(&message);
    }

    /// 连接变化后放弃进行中的下载，并重试未能下载的图片。
    pub fn restart(&mut self) {
        self.loading.clear();
        self.failed.retain(|_, reason| *reason != Status::Failed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn cached_thumbnails_keep_the_source_aspect_ratio() {
        let red = Rgba([255, 0, 0, 255]);
        for (source, shown) in [
            ((960, 360), (640, 240)),
            ((100, 800), (60, 480)),
            ((20, 10), (640, 320)),
        ] {
            let image = RgbaImage::from_pixel(source.0, source.1, red);
            let thumbnail = Thumbnail::new(image.into());
            let pixels = Thumbnail::from_png(&thumbnail.png()).unwrap().into_pixels();
            assert_eq!(pixels.dimensions(), shown, "{source:?}");
            assert!(pixels.pixels().all(|pixel| *pixel == red));
        }
    }

    #[test]
    fn thumbnail_cache_accepts_old_canvases_and_rejects_invalid_sizes() {
        let png = |w, h| Thumbnail(RgbaImage::new(w, h)).png();
        assert!(Thumbnail::from_png(&png(640, 480)).is_some());
        for (w, h) in [(641, 480), (640, 481), (320, 240)] {
            assert!(Thumbnail::from_png(&png(w, h)).is_none());
        }
    }

    #[test]
    fn visible_pictures_load_before_the_ones_above() {
        let order: Vec<_> = nearby(100, Some(50)).collect();
        assert_eq!(order[..2], [50, 51]);
        assert_eq!(order[30..], [49, 48, 47, 46]);
        assert_eq!(nearby(3, None).collect::<Vec<_>>(), [2, 1, 0]);
        assert_eq!(nearby(2, Some(1)).collect::<Vec<_>>(), [1, 0]);
        assert_eq!(nearby(0, None).count(), 0);
    }

    #[test]
    fn downloads_are_limited_and_failures_wait_for_a_restart() {
        let mut cache = Thumbnails::default();
        assert_eq!(cache.start(1..=9), [1, 2, 3]);
        assert!(cache.start(1..=9).is_empty());
        cache.finish(1, Ok("图"));
        cache.finish(2, Err(Status::Failed));
        assert_eq!(cache.status(1), Status::Ready);
        assert_eq!(cache.status(2), Status::Failed);
        assert_eq!(cache.start(1..=9), [4, 5]);
        cache.finish(4, Err(Status::Unreadable));
        cache.restart();
        cache.finish(3, Ok("断线前的结果"));
        assert_eq!(cache.status(3), Status::Loading);
        assert_eq!(cache.status(4), Status::Unreadable);
        assert_eq!(cache.start(1..=9), [2, 3, 5], "无法解码的图片不再下载");
    }

    #[test]
    fn the_least_recently_shown_picture_is_dropped() {
        let mut cache = Thumbnails::default();
        for id in 0..CACHED as i64 {
            assert_eq!(cache.start([id].into_iter()), [id]);
            cache.finish(id, Ok(()));
        }
        cache.start([0].into_iter());
        cache.start([99].into_iter());
        cache.finish(99, Ok(()));
        assert!(cache.get(0).is_some());
        assert!(cache.get(1).is_none());
        cache.forget(0);
        assert!(cache.get(0).is_none());
    }
}
