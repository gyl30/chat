//! 不依赖具体窗口框架的媒体处理、桌面通知和本地偏好。
pub mod annotation;
pub mod avatar;
pub mod clipboard;
pub mod desktop;
pub mod downloads;
pub mod emoji;
pub mod notifications;
pub mod picture_files;
pub mod preferences;
pub mod rich_text;
pub mod scale;
pub mod screen;
pub mod thumbnails;
pub mod voice;

/// 与 Qt 的 QLocale::formattedDataSize 一致，`digits` 是小数位数。
pub fn size_text(bytes: u64, digits: usize) -> String {
    if bytes < 1024 {
        return format!("{bytes} 字节");
    }
    let power = (bytes.ilog2() / 10).min(6);
    let value = bytes as f64 / 1024f64.powi(power as i32);
    let unit = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"][power as usize - 1];
    format!("{value:.digits$} {unit}")
}

pub fn decode_picture(path: &std::path::Path) -> Result<image::DynamicImage, String> {
    let reader = ::image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|_| "无法识别图片")?;
    let format = reader.format().ok_or("图片格式未知")?;
    if !matches!(
        format,
        ::image::ImageFormat::Jpeg | ::image::ImageFormat::Png
    ) {
        return Err("仅支持 PNG 与 JPEG 预览".into());
    }
    let (w, h) = reader.into_dimensions().map_err(|_| "图片格式无效")?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16 * 1024 * 1024 {
        return Err("图片尺寸过大，请选择另存为".into());
    }
    let mut reader = ::image::ImageReader::open(path).map_err(|_| "无法打开图片")?;
    reader.set_format(format);
    reader.decode().map_err(|_| "图片解码失败".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(size_text(812, 1), "812 字节");
        assert_eq!(size_text(1024, 1), "1.0 KiB");
        assert_eq!(size_text(237_978, 1), "232.4 KiB");
        assert_eq!(size_text(5 << 30, 2), "5.00 GiB");
    }
}
