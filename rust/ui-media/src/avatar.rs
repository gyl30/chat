use ::image::{ImageFormat, ImageReader, imageops::FilterType};
use chat_client::Transfer;
use chat_client::media::Avatar;
use std::sync::Arc;

use std::io::Cursor;

const ORIGINAL_LIMIT: u64 = 32 * 1024 * 1024;
const PIXEL_LIMIT: u64 = 16 * 1024 * 1024;

pub fn thumbnail(data: &[u8], size: u32) -> Result<::image::DynamicImage, String> {
    let format = ::image::guess_format(data).map_err(|_| "无法识别图片")?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg) {
        return Err("请选择 PNG 或 JPEG 图片".into());
    }
    let (w, h) = ImageReader::with_format(Cursor::new(data), format)
        .into_dimensions()
        .map_err(|_| "图片格式无效")?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > PIXEL_LIMIT {
        return Err("图片尺寸超过限制".into());
    }
    let input = ImageReader::with_format(Cursor::new(data), format)
        .decode()
        .map_err(|_| "无法读取图片")?;
    let edge = w.min(h);
    Ok(input
        .crop_imm((w - edge) / 2, (h - edge) / 2, edge, edge)
        .resize_exact(size, size, FilterType::Lanczos3))
}

pub fn prepare(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let f = std::fs::File::open(path).map_err(|_| "无法打开头像文件")?;
    if !f
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= ORIGINAL_LIMIT)
    {
        return Err("请选择小于 32 MiB 的图片文件".into());
    }
    let mut original = Vec::new();
    f.take(ORIGINAL_LIMIT + 1)
        .read_to_end(&mut original)
        .map_err(|_| "无法读取头像文件")?;
    if original.len() as u64 > ORIGINAL_LIMIT {
        return Err("图片文件过大".into());
    }
    let mut png = Cursor::new(Vec::new());
    thumbnail(&original, 256)?
        .to_rgba8()
        .write_to(&mut png, ImageFormat::Png)
        .map_err(|_| "无法生成头像")?;
    Ok(png.into_inner())
}

pub async fn edit(transfer: Arc<Transfer>, target: Avatar) -> Result<Option<i64>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("图片", &["png", "jpg", "jpeg"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let png = tokio::task::spawn_blocking(move || prepare(file.path()))
        .await
        .map_err(|_| "头像处理失败")??;
    let group = match target {
        Avatar::User(_) => None,
        Avatar::Group(g) => Some(g),
    };
    transfer.set_avatar(group, &png).await.map(Some)
}
