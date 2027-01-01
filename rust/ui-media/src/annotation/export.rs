use image::RgbaImage;
use rfd::AsyncFileDialog;
use std::io;
use std::sync::{Arc, Weak};

pub fn dialog(name: &str) -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new()
        .set_title("保存截图")
        .set_file_name(name)
        .add_filter("PNG 图片", &["png"])
        .add_filter("JPEG 图片", &["jpg", "jpeg"]);
    match directories::UserDirs::new().and_then(|dirs| dirs.picture_dir().map(Into::into)) {
        Some(folder) => dialog.set_directory::<std::path::PathBuf>(folder),
        None => dialog,
    }
}

/// 返回是否已经保存。取消选择或截图已经关闭时不写文件。
pub async fn save(
    dialog: AsyncFileDialog,
    image: Arc<RgbaImage>,
    session: Weak<()>,
) -> io::Result<bool> {
    let Some(file) = dialog.save_file().await else {
        return Ok(false);
    };
    tokio::task::spawn_blocking(move || write_image(file.path(), &image, session)).await?
}

fn write_image(path: &std::path::Path, image: &RgbaImage, session: Weak<()>) -> io::Result<bool> {
    use image::{DynamicImage, ImageFormat};
    if session.upgrade().is_none() {
        return Ok(false);
    }
    let format = ImageFormat::from_path(path).map_err(io::Error::other)?;
    let image: DynamicImage = match format {
        ImageFormat::Png => image.clone().into(),
        ImageFormat::Jpeg => DynamicImage::from(image.clone()).into_rgb8().into(),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    image
        .write_to(&mut temp, format)
        .map_err(io::Error::other)?;
    if session.upgrade().is_none() {
        return Ok(false);
    }
    temp.persist(path)?;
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
            assert!(write_image(&path, &RgbaImage::new(100, 80), ticket.clone()).unwrap());
            assert_eq!(
                image::open(path).unwrap().into_rgba8().dimensions(),
                (100, 80)
            );
        }
        let unsupported = dir.path().join("截图.txt");
        assert!(write_image(&unsupported, &RgbaImage::new(100, 80), ticket.clone()).is_err());
        assert!(!unsupported.exists());
        drop(session);
        let stale = dir.path().join("已取消.png");
        assert!(!write_image(&stale, &RgbaImage::new(100, 80), ticket).unwrap());
        assert!(!stale.exists());
    }
}
