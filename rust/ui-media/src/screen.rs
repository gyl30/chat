//! 读取各屏幕的画面，并让截图窗口盖住对应的屏幕。
use image::RgbaImage;
use std::sync::Arc;

type Error = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Error>;

/// 一个屏幕在桌面中的位置，单位是物理像素。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Monitor {
    fn contains(self, (x, y): (i32, i32)) -> bool {
        let inside = |at: i32, start: i32, size: u32| {
            i64::from(at) >= i64::from(start) && i64::from(at) < i64::from(start) + i64::from(size)
        };
        inside(x, self.x, self.width) && inside(y, self.y, self.height)
    }
}

#[derive(Clone, Debug)]
pub struct Shot {
    pub image: Arc<RgbaImage>,
    /// 桌面门户只给出整个桌面的图片，Wayland 客户端也不能选择屏幕，这时为 None。
    pub monitor: Option<Monitor>,
    /// 指针在这个屏幕上时相对屏幕左上角的位置。
    pub pointer: Option<(i32, i32)>,
}

/// 镜像输出会报告相同的区域，只保留一个。
#[cfg(target_os = "linux")]
fn visible_monitors(reported: impl Iterator<Item = Monitor>, desktop: (u32, u32)) -> Vec<Monitor> {
    let mut monitors: Vec<Monitor> = Vec::new();
    for monitor in reported {
        let (right, bottom) = (
            (i64::from(monitor.x) + i64::from(monitor.width)).min(desktop.0.into()),
            (i64::from(monitor.y) + i64::from(monitor.height)).min(desktop.1.into()),
        );
        let (x, y) = (monitor.x.max(0), monitor.y.max(0));
        let (width, height) = (right - i64::from(x), bottom - i64::from(y));
        if width <= 0 || height <= 0 {
            continue;
        }
        let visible = Monitor {
            x,
            y,
            width: width as u32,
            height: height as u32,
        };
        if !monitors.contains(&visible) {
            monitors.push(visible);
        }
    }
    if monitors.is_empty() {
        monitors.push(Monitor {
            x: 0,
            y: 0,
            width: desktop.0,
            height: desktop.1,
        });
    }
    monitors
}

fn check_dimensions(width: u32, height: u32) -> Result<()> {
    if !(1..=65_535).contains(&width)
        || !(1..=65_535).contains(&height)
        || u64::from(width) * u64::from(height) * 4 > 128 * 1024 * 1024
    {
        return Err("unsupported desktop size".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub async fn grab() -> Result<Option<Vec<Shot>>> {
    use ashpd::desktop::{ResponseError, screenshot::Screenshot};
    use std::env;

    if env::var_os("WAYLAND_DISPLAY").is_none()
        && env::var("XDG_SESSION_TYPE").as_deref() != Ok("wayland")
        && env::var_os("DISPLAY").is_some()
    {
        return Ok(Some(tokio::task::spawn_blocking(x11::grab).await??));
    }

    let request = Screenshot::request().interactive(false).send().await?;
    let screenshot = match request.response() {
        Ok(value) => value,
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let path = url::Url::parse(screenshot.uri().as_str())?
        .to_file_path()
        .map_err(|_| "expected a local screenshot")?;
    tokio::task::spawn_blocking(move || {
        use image::{DynamicImage, ImageDecoder, ImageReader};
        let decoder = ImageReader::open(&path)?
            .with_guessed_format()?
            .into_decoder()?;
        let (width, height) = decoder.dimensions();
        check_dimensions(width, height)?;
        let image = DynamicImage::from_decoder(decoder)?.into_rgba8();
        let _ = std::fs::remove_file(path);
        Ok(Some(vec![Shot {
            image: Arc::new(image),
            monitor: None,
            pointer: None,
        }]))
    })
    .await?
}

#[cfg(target_os = "linux")]
pub use x11::cover;

#[cfg(target_os = "linux")]
mod x11;

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub async fn grab() -> Result<Option<Vec<Shot>>> {
    tokio::task::spawn_blocking(|| {
        let mut shots = Vec::new();
        for screen in xcap::Monitor::all()? {
            check_dimensions(screen.width()?, screen.height()?)?;
            let image = screen.capture_image()?;
            let scale = if cfg!(target_os = "macos") {
                screen.scale_factor()?
            } else {
                1.
            };
            let monitor = Monitor {
                x: (screen.x()? as f32 * scale) as i32,
                y: (screen.y()? as f32 * scale) as i32,
                width: image.width(),
                height: image.height(),
            };
            shots.push(Shot {
                image: Arc::new(image),
                monitor: Some(monitor),
                pointer: None,
            });
        }
        if shots.is_empty() {
            return Err("missing display".into());
        }
        Ok(Some(shots))
    })
    .await?
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn monitor(x: i32, y: i32, width: u32, height: u32) -> Monitor {
        Monitor {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn monitors_are_clipped_to_the_desktop_and_mirrors_are_merged() {
        let left = monitor(0, 120, 1280, 800);
        let right = monitor(1280, 0, 1920, 1080);
        let reported = [left, right, left, monitor(5000, 0, 100, 100)];
        let desktop = (3200, 1080);
        assert_eq!(
            visible_monitors(reported.into_iter(), desktop),
            [left, right]
        );
        assert_eq!(
            visible_monitors([monitor(-10, 0, 100, 2000)].into_iter(), desktop),
            [monitor(0, 0, 90, 1080)]
        );
        assert_eq!(
            visible_monitors(std::iter::empty(), desktop),
            [monitor(0, 0, 3200, 1080)]
        );
    }

    #[test]
    fn neighbouring_monitors_never_both_contain_the_pointer() {
        let (left, right) = (monitor(0, 0, 1280, 800), monitor(1280, 0, 800, 600));
        assert!(left.contains((1279, 799)) && !right.contains((1279, 799)));
        assert!(right.contains((1280, 0)) && !left.contains((1280, 0)));
        assert!(!right.contains((1280, 700)));
    }
}
