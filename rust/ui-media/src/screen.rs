use image::RgbaImage;

type Error = Box<dyn std::error::Error + Send + Sync>;
type Result<T> = std::result::Result<T, Error>;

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
pub async fn grab() -> Result<Option<RgbaImage>> {
    use ashpd::desktop::{ResponseError, screenshot::Screenshot};
    use std::env;

    if env::var_os("WAYLAND_DISPLAY").is_none()
        && env::var("XDG_SESSION_TYPE").as_deref() != Ok("wayland")
        && env::var_os("DISPLAY").is_some()
    {
        return Ok(Some(tokio::task::spawn_blocking(x11).await??));
    }

    let request = Screenshot::request()
        .interactive(true)
        .modal(true)
        .send()
        .await?;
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
        let decoder = ImageReader::open(path)?
            .with_guessed_format()?
            .into_decoder()?;
        let (width, height) = decoder.dimensions();
        check_dimensions(width, height)?;
        Ok(Some(DynamicImage::from_decoder(decoder)?.into_rgba8()))
    })
    .await?
}

#[cfg(target_os = "linux")]
fn x11() -> Result<RgbaImage> {
    use x11rb::{
        connection::Connection,
        protocol::xproto::{ConnectionExt, ImageFormat, ImageOrder},
    };

    let (connection, index) = x11rb::connect(None)?;
    let setup = connection.setup();
    let screen = &setup.roots[index];
    let (width, height) = (screen.width_in_pixels, screen.height_in_pixels);
    check_dimensions(width.into(), height.into())?;
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|depth| &depth.visuals)
        .find(|visual| visual.visual_id == screen.root_visual)
        .ok_or("missing root visual")?;
    let format = setup
        .pixmap_formats
        .iter()
        .find(|f| f.depth == screen.root_depth)
        .ok_or("missing pixmap format")?;
    if format.bits_per_pixel != 32
        || (visual.red_mask, visual.green_mask, visual.blue_mask) != (0xff0000, 0xff00, 0xff)
    {
        return Err("unsupported X11 pixel format".into());
    }
    let mut bytes = connection
        .get_image(
            ImageFormat::Z_PIXMAP,
            screen.root,
            0,
            0,
            width,
            height,
            u32::MAX,
        )?
        .reply()?
        .data;
    for pixel in bytes.chunks_exact_mut(4) {
        if setup.image_byte_order == ImageOrder::MSB_FIRST {
            pixel.reverse();
        }
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    RgbaImage::from_raw(width.into(), height.into(), bytes)
        .ok_or_else(|| "incomplete X11 image".into())
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub async fn grab() -> Result<Option<RgbaImage>> {
    tokio::task::spawn_blocking(|| {
        let screen = xcap::Monitor::all()?
            .into_iter()
            .find(|monitor| monitor.is_primary().unwrap_or(false))
            .ok_or("missing primary display")?;
        check_dimensions(screen.width()?, screen.height()?)?;
        Ok(Some(screen.capture_image()?))
    })
    .await?
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub async fn grab() -> Result<Option<RgbaImage>> {
    Err("screenshot unavailable".into())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    #[ignore = "run only inside an isolated Xvfb with a synthetic #3478ab root"]
    fn reads_xvfb_root() {
        assert_eq!(std::env::var("CHAT_TEST_XVFB").unwrap(), "isolated");
        let image = super::x11().unwrap();
        assert_eq!(image.dimensions(), (800, 600));
        assert!(image.pixels().all(|p| p.0 == [0x34, 0x78, 0xab, 255]));
    }
}
