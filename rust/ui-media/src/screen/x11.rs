use super::{Error, Monitor, Result, Shot, check_dimensions, visible_monitors};
use image::RgbaImage;
use std::{sync::Arc, time::Duration};
use x11rb::{
    CURRENT_TIME,
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        xproto::{
            ClientMessageEvent, ConfigureWindowAux, ConnectionExt, EventMask, ImageFormat,
            ImageOrder, InputFocus, MapState, Screen, StackMode,
        },
    },
};

pub fn grab() -> Result<Vec<Shot>> {
    let (connection, index) = x11rb::connect(None)?;
    let screen = &connection.setup().roots[index];
    let desktop = (
        screen.width_in_pixels.into(),
        screen.height_in_pixels.into(),
    );
    // RandR 1.5 之前没有显示器列表，把整个桌面当作一个屏幕。
    let reported = connection
        .randr_get_monitors(screen.root, true)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.monitors)
        .unwrap_or_default();
    let monitors = visible_monitors(
        reported.iter().map(|monitor| Monitor {
            x: monitor.x.into(),
            y: monitor.y.into(),
            width: monitor.width.into(),
            height: monitor.height.into(),
        }),
        desktop,
    );
    let pointer = connection.query_pointer(screen.root)?.reply()?;
    let pointer = (i32::from(pointer.root_x), i32::from(pointer.root_y));
    monitors
        .into_iter()
        .map(|monitor| {
            Ok(Shot {
                image: Arc::new(read(&connection, screen, monitor)?),
                monitor: Some(monitor),
                pointer: monitor
                    .contains(pointer)
                    .then_some((pointer.0 - monitor.x, pointer.1 - monitor.y)),
            })
        })
        .collect()
}

fn read(connection: &impl Connection, screen: &Screen, area: Monitor) -> Result<RgbaImage> {
    let setup = connection.setup();
    check_dimensions(area.width, area.height)?;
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
            area.x.try_into()?,
            area.y.try_into()?,
            area.width.try_into()?,
            area.height.try_into()?,
            u32::MAX,
        )?
        .reply()?
        .data;
    for pixel in bytes.as_chunks_mut::<4>().0 {
        if setup.image_byte_order == ImageOrder::MSB_FIRST {
            pixel.reverse();
        }
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    RgbaImage::from_raw(area.width, area.height, bytes).ok_or_else(|| "incomplete X11 image".into())
}

/// 让窗口正好盖住一个屏幕。winit 的全屏只会使用它认为窗口所在的屏幕，因此直接设置。
pub async fn cover(window: u64, monitor: Monitor, focus: bool) -> Result<()> {
    tokio::task::spawn_blocking(move || place(window.try_into()?, monitor, focus)).await?
}

fn place(window: u32, monitor: Monitor, focus: bool) -> Result<()> {
    let (connection, index) = x11rb::connect(None)?;
    let root = connection.setup().roots[index].root;
    let atom = |name: &str| -> Result<u32> {
        Ok(connection
            .intern_atom(false, name.as_bytes())?
            .reply()?
            .atom)
    };
    for _ in 0..50 {
        let shown = connection.get_window_attributes(window)?.reply()?.map_state;
        if shown == MapState::VIEWABLE {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    connection
        .configure_window(
            window,
            &ConfigureWindowAux::new()
                .x(monitor.x)
                .y(monitor.y)
                .width(monitor.width)
                .height(monitor.height)
                .stack_mode(StackMode::ABOVE),
        )?
        .check()?;
    let managed = connection
        .get_property(
            false,
            root,
            atom("_NET_SUPPORTING_WM_CHECK")?,
            x11rb::protocol::xproto::AtomEnum::ANY,
            0,
            1,
        )?
        .reply()?
        .value_len
        > 0;
    if managed {
        let send = |kind: u32, data: [u32; 5]| -> Result<()> {
            let mask = EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT;
            let message = ClientMessageEvent::new(32, window, kind, data);
            connection
                .send_event(false, root, mask, message)?
                .check()
                .map_err(Error::from)
        };
        let fullscreen = atom("_NET_WM_STATE_FULLSCREEN")?;
        send(atom("_NET_WM_STATE")?, [1, fullscreen, 0, 1, 0])?;
        if focus {
            send(atom("_NET_ACTIVE_WINDOW")?, [1, CURRENT_TIME, 0, 0, 0])?;
        }
    } else if focus {
        connection
            .set_input_focus(InputFocus::POINTER_ROOT, window, CURRENT_TIME)?
            .check()?;
    }
    Ok(())
}
