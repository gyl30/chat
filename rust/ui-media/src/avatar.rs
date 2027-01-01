use ::image::{ImageFormat, ImageReader, imageops::FilterType};
use chat_client::Transfer;
use chat_client::media::Avatar;
use std::sync::Arc;

use std::io::Cursor;

const SIZE_LIMIT: u64 = 1024 * 1024;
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
    let original = read(path).ok_or("无法读取图片，头像文件不得超过 1 MiB。")?;
    let square = thumbnail(&original, 256)
        .map_err(|_| "请选择完整的 PNG 或 JPEG 图片，最多 1600 万像素。")?;
    let mut png = Cursor::new(Vec::new());
    square
        .to_rgba8()
        .write_to(&mut png, ImageFormat::Png)
        .ok()
        .map(|()| png.into_inner())
        .filter(|png| png.len() as u64 <= SIZE_LIMIT)
        .ok_or_else(|| "无法生成 PNG 头像，请尝试其他图片。".into())
}

fn read(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(SIZE_LIMIT + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= SIZE_LIMIT).then_some(data)
}

async fn pick() -> Result<Option<Vec<u8>>, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("更换头像")
        .add_filter("图片", &["png", "jpg", "jpeg"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let png = tokio::task::spawn_blocking(move || prepare(file.path()))
        .await
        .map_err(|_| "头像处理失败")??;
    Ok(Some(png))
}

pub async fn edit_bot(transfer: Arc<Transfer>, bot: i64) -> Result<Option<i64>, String> {
    let Some(png) = pick().await? else {
        return Ok(None);
    };
    transfer.set_bot_avatar(bot, &png).await.map(Some)
}

pub async fn edit(transfer: Arc<Transfer>, target: Avatar) -> Result<Option<i64>, String> {
    let Some(png) = pick().await? else {
        return Ok(None);
    };
    let group = match target {
        Avatar::User(_) => None,
        Avatar::Group(g) => Some(g),
    };
    transfer.set_avatar(group, &png).await.map(Some)
}
