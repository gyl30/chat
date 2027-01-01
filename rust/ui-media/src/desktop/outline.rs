//! X11 窗口的圆角。iced 不能把所有内容裁成圆角，因此由服务器裁剪窗口。
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::LazyLock;
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::{
        shape::{ConnectionExt as _, SK, SO},
        xproto::{ClipOrdering, ConnectionExt as _, Rectangle},
    },
    rust_connection::RustConnection,
};

static SERVER: LazyLock<Option<(RustConnection, usize)>> =
    LazyLock::new(|| x11rb::connect(None).ok());

/// Qt 仅在 X11 合成管理器接管当前屏幕时给菜单添加阴影。
pub fn menu_shadows() -> bool {
    static ENABLED: LazyLock<bool> = LazyLock::new(|| {
        let Some((server, screen)) = SERVER.as_ref() else {
            return false;
        };
        compositor_owner(server, *screen).is_ok_and(|owner| owner != x11rb::NONE)
    });
    *ENABLED
}

fn compositor_owner(server: &RustConnection, screen: usize) -> Result<u32, ReplyError> {
    let name = format!("_NET_WM_CM_S{screen}");
    let atom = server.intern_atom(true, name.as_bytes())?.reply()?.atom;
    if atom == x11rb::NONE {
        return Ok(x11rb::NONE);
    }
    Ok(server.get_selection_owner(atom)?.reply()?.owner)
}

/// `width` 是窗口的逻辑宽度，用来换算圆角的像素。半径为 0 时恢复直角。
pub fn round_window(window: &(impl HasWindowHandle + ?Sized), width: f32, radius: f32) {
    let id = match window.window_handle().map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Xlib(handle)) => handle.window as u32,
        Ok(RawWindowHandle::Xcb(handle)) => handle.window.get(),
        _ => return,
    };
    if let Some((server, _)) = SERVER.as_ref() {
        let _ = shape(server, id, width, radius);
    }
}

fn shape(server: &RustConnection, id: u32, width: f32, radius: f32) -> Result<(), ReplyError> {
    let size = server.get_geometry(id)?.reply()?;
    let radius = radius * f32::from(size.width) / width.max(1.);
    let rows = rows(size.width, size.height, radius);
    server.shape_rectangles(
        SO::SET,
        SK::BOUNDING,
        ClipOrdering::YX_BANDED,
        id,
        0,
        0,
        &rows,
    )?;
    server.flush()?;
    Ok(())
}

/// 圆角矩形按行拆成的矩形，中间没有圆角的部分合成一个。
fn rows(width: u16, height: u16, radius: f32) -> Vec<Rectangle> {
    let corner = (radius.ceil() as u16).min(height / 2).min(width / 2);
    let row = |y: u16, height: u16, inset: u16| Rectangle {
        x: inset as i16,
        y: y as i16,
        width: width - 2 * inset,
        height,
    };
    let inset = |line: u16| {
        let rise = radius - f32::from(line) - 0.5;
        (radius - (radius * radius - rise * rise).max(0.).sqrt()).round() as u16
    };
    let top = (0..corner).map(|line| row(line, 1, inset(line)));
    let middle = [row(corner, height - 2 * corner, 0)];
    let bottom = (0..corner).rev();
    top.chain(middle)
        .chain(bottom.map(|line| row(height - 1 - line, 1, inset(line))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_are_cut_symmetrically_and_the_middle_is_whole() {
        let cut = rows(100, 60, 8.);
        assert_eq!(cut.len(), 17);
        assert_eq!((cut[0].x, cut[0].width), (cut[16].x, cut[16].width));
        assert!(cut[0].x > cut[1].x && cut[7].x == 0);
        assert_eq!((cut[8].y, cut[8].height, cut[8].width), (8, 44, 100));
        assert_eq!(cut.iter().map(|row| row.height).sum::<u16>(), 60);
        let square = rows(100, 60, 0.);
        assert_eq!(
            (square.len(), square[0].width, square[0].height),
            (1, 100, 60)
        );
    }
}
