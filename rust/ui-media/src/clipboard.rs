//! 剪贴板只在用户发起复制或粘贴时访问。图片保存在受临时目录管理的私有文件中。
use arboard::{Clipboard, ImageData};
use image::{DynamicImage, RgbaImage};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// 同一会话可同时预览的粘贴图片和截图数量。
pub const MAX_PICTURES: usize = 9;

const LIMIT: usize = 128 * 1024 * 1024;

/// X11 和 Wayland 需要在复制操作结束后继续持有剪贴板。
#[derive(Default)]
pub struct Owner(Option<Clipboard>);

impl Owner {
    pub fn copy_image(&mut self, image: RgbaImage) -> Result<(), String> {
        let mut clipboard = Clipboard::new().map_err(|_| "无法打开剪贴板")?;
        clipboard
            .set_image(ImageData {
                width: image.width() as usize,
                height: image.height() as usize,
                bytes: image.into_raw().into(),
            })
            .map_err(|_| "无法复制图片")?;
        self.0 = Some(clipboard);
        Ok(())
    }

    pub fn copy(&mut self, text: &str) -> Result<(), String> {
        let mut clipboard = Clipboard::new().map_err(|_| "无法打开剪贴板")?;
        clipboard.set_text(text).map_err(|_| "无法复制文本")?;
        self.0 = Some(clipboard);
        Ok(())
    }
}

pub struct Picture {
    pub directory: TempDir,
    pub path: PathBuf,
    pub dimensions: (u32, u32),
    pub preview: RgbaImage,
}

impl Picture {
    pub fn stage(image: RgbaImage, bounds: (u32, u32)) -> Result<Self, String> {
        let dimensions = image.dimensions();
        check_size(dimensions, image.as_raw().len())?;
        let directory = tempfile::tempdir().map_err(|_| "无法创建剪贴板图片目录")?;
        let time = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |time| time.as_nanos());
        let path = directory.path().join(format!("图片-{time}.png"));
        image
            .save(&path)
            .map_err(|_| "剪贴板图片保存失败，请检查磁盘空间和写入权限")?;
        let preview = DynamicImage::ImageRgba8(image)
            .thumbnail(dimensions.0.min(bounds.0), dimensions.1.min(bounds.1))
            .into_rgba8();
        Ok(Self {
            directory,
            path,
            dimensions,
            preview,
        })
    }
}

/// 剪贴板中可以粘贴到输入框的内容。
pub enum Clip {
    /// 从文件管理器复制的图片文件。
    Files(Vec<PathBuf>),
    Picture(Box<Picture>),
    Text(String),
}

impl Clip {
    pub fn read(bounds: (u32, u32)) -> Result<Option<Self>, String> {
        let mut clipboard = Clipboard::new().map_err(|_| "无法打开剪贴板")?;
        let files = clipboard.get().file_list().unwrap_or_default();
        if !files.is_empty() && files.iter().all(|path| is_picture(path)) {
            return Ok(Some(Self::Files(files)));
        }
        if let Ok(image) = clipboard.get_image() {
            let picture = decode(image).and_then(|image| Picture::stage(image, bounds))?;
            return Ok(Some(Self::Picture(Box::new(picture))));
        }
        let text = clipboard.get_text().ok();
        let text = text.or_else(|| (!files.is_empty()).then(|| links(&files)));
        Ok(text.map(Self::Text))
    }
}

/// 剪贴板中只有文件地址时粘贴地址，每行一个，中文和空格不编码。
fn links(files: &[PathBuf]) -> String {
    let links: Vec<String> = files
        .iter()
        .map(|path| {
            let path = path.to_string_lossy().replace('%', "%25");
            format!("file://{}", path.replace('#', "%23").replace('?', "%3F"))
        })
        .collect();
    if let [link] = links.as_slice() {
        return link.clone();
    }
    links.iter().map(|link| format!("{link}\n")).collect()
}

/// 按扩展名判断，与发送时登记的附件类型一致。
pub fn is_picture(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg"]
                .iter()
                .any(|kind| extension.eq_ignore_ascii_case(kind))
        })
}

fn check_size((width, height): (u32, u32), len: usize) -> Result<(), String> {
    if width == 0
        || height == 0
        || len > LIMIT
        || u64::from(width) * u64::from(height) > (LIMIT / 4) as u64
    {
        return Err("图片尺寸超出限制，请另存为文件后上传".into());
    }
    if width as usize * height as usize * 4 != len {
        return Err("图片数据无效".into());
    }
    Ok(())
}

fn decode(image: ImageData<'_>) -> Result<RgbaImage, String> {
    let w = u32::try_from(image.width).map_err(|_| "图片宽度超出限制")?;
    let h = u32::try_from(image.height).map_err(|_| "图片高度超出限制")?;
    check_size((w, h), image.bytes.len())?;
    RgbaImage::from_raw(w, h, image.bytes.into_owned()).ok_or_else(|| "图片数据无效".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_files_paste_as_readable_addresses() {
        let files = ["/文档/a b#1.pdf", "/c%.txt"].map(PathBuf::from);
        assert_eq!(links(&files[..1]), "file:///文档/a b%231.pdf");
        assert_eq!(
            links(&files),
            "file:///文档/a b%231.pdf\nfile:///c%25.txt\n"
        );
    }

    #[test]
    fn clipboard_dimensions_must_match_rgba_buffer() {
        for (width, height) in [(0, 1), (2, 1), (usize::MAX, usize::MAX), (32768, 32768)] {
            assert!(
                decode(ImageData {
                    width,
                    height,
                    bytes: vec![0; 4].into()
                })
                .is_err()
            );
        }
    }

    #[test]
    fn preview_is_bounded_and_dropping_it_removes_the_full_size_file() {
        let picture = Picture::stage(RgbaImage::new(600, 300), (480, 320)).unwrap();
        let path = picture.path.clone();
        assert_eq!(image::image_dimensions(&path).unwrap(), (600, 300));
        assert_eq!(picture.preview.dimensions(), (480, 240));
        drop(picture);
        assert!(!path.exists());
    }
}
