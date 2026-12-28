use image::RgbaImage;
use std::sync::Weak;

pub async fn save(image: RgbaImage, session: Weak<()>, name: String) -> Result<bool, String> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("保存截图")
        .set_file_name(name)
        .add_filter("PNG 图片", &["png"])
        .add_filter("JPEG 图片", &["jpg", "jpeg"])
        .save_file()
        .await
    else {
        return Ok(false);
    };
    tokio::task::spawn_blocking(move || write_image(file.path(), image, session))
        .await
        .map_err(|_| "无法启动图片保存任务")?
        .map_err(|_| "无法保存图片，请选择其他位置".to_string())
}

fn write_image(path: &std::path::Path, image: RgbaImage, session: Weak<()>) -> Result<bool, ()> {
    use image::{DynamicImage, ImageFormat};
    if session.upgrade().is_none() {
        return Ok(false);
    }
    let format = ImageFormat::from_path(path).map_err(|_| ())?;
    let image = match format {
        ImageFormat::Png => DynamicImage::ImageRgba8(image),
        ImageFormat::Jpeg => DynamicImage::ImageRgba8(image).into_rgb8().into(),
        _ => return Err(()),
    };
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or(())?).map_err(|_| ())?;
    image.write_to(&mut temp, format).map_err(|_| ())?;
    if session.upgrade().is_none() {
        return Ok(false);
    }
    temp.persist(path).map_err(|_| ())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn save_writes_only_supported_formats_for_the_live_session() {
        let dir = tempfile::tempdir().unwrap();
        let session = Arc::new(());
        let ticket = Arc::downgrade(&session);
        for name in ["截图.png", "截图.jpeg"] {
            let path = dir.path().join(name);
            assert!(write_image(&path, RgbaImage::new(100, 80), ticket.clone()).unwrap());
            assert_eq!(
                image::open(path).unwrap().into_rgba8().dimensions(),
                (100, 80)
            );
        }
        let unsupported = dir.path().join("截图.txt");
        assert!(write_image(&unsupported, RgbaImage::new(100, 80), ticket.clone()).is_err());
        assert!(!unsupported.exists());
        drop(session);
        let stale = dir.path().join("已取消.png");
        assert!(!write_image(&stale, RgbaImage::new(100, 80), ticket).unwrap());
        assert!(!stale.exists());
    }
}
