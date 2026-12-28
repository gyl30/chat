use gpui::{App, Window};

pub fn install(window: &Window, cx: &App, policy: chat_ui_core::ClosePolicy) {
    window.on_window_should_close(cx, move |window, cx| {
        if !policy.hide_on_close() {
            return true;
        }
        if !map_window(window, cx, false) {
            window.minimize_window();
        }
        false
    });
}

pub fn restore(window: &Window, cx: &App) {
    map_window(window, cx, true);
    window.activate_window();
}

// GPUI 的 Linux 实现没有应用级 hide。X11 只映射或取消映射当前窗口。
#[cfg(target_os = "linux")]
fn map_window(window: &Window, _: &App, visible: bool) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::protocol::xproto::ConnectionExt;
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let id = match handle.as_raw() {
        RawWindowHandle::Xcb(xid) => xid.window.get(),
        RawWindowHandle::Xlib(xid) => xid.window as u32,
        _ => return false,
    };
    let Ok((connection, _)) = x11rb::connect(None) else {
        return false;
    };
    let result = if visible {
        connection.map_window(id)
    } else {
        connection.unmap_window(id)
    };
    result.is_ok_and(|cookie| cookie.check().is_ok())
}

#[cfg(target_os = "macos")]
fn map_window(_: &Window, cx: &App, visible: bool) -> bool {
    if visible {
        cx.activate(true);
    } else {
        cx.hide();
    }
    true
}

#[cfg(target_os = "windows")]
fn map_window(window: &Window, _: &App, visible: bool) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsWindowVisible, SW_HIDE, SW_SHOW, ShowWindow,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let hwnd = handle.hwnd.get() as _;
    // SAFETY: 在创建窗口的界面线程同步使用借自存活窗口的 HWND。
    unsafe {
        ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
        (IsWindowVisible(hwnd) != 0) == visible
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn map_window(_: &Window, _: &App, _: bool) -> bool {
    false
}
