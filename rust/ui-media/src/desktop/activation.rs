/// 仅交给触发该操作的窗口，避免把通知令牌放进全局环境或调试输出。
#[derive(Clone, PartialEq, Eq)]
pub struct ActivationToken(String);

impl std::fmt::Debug for ActivationToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ActivationToken")
    }
}

impl ActivationToken {
    #[cfg(target_os = "linux")]
    pub(crate) fn new(token: String) -> Option<Self> {
        (!token.is_empty() && token.len() <= 4096 && !token.contains('\0')).then_some(Self(token))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[cfg(not(target_os = "linux"))]
    pub fn activate<T: ?Sized>(self, _: &T) {}
}

#[cfg(target_os = "linux")]
mod wayland {
    use super::ActivationToken;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use wayland_client::{
        Connection, Dispatch, Proxy, QueueHandle,
        backend::{Backend, ObjectId},
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_registry, wl_surface::WlSurface},
    };
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    struct Registry;
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Registry {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    wayland_client::delegate_noop!(Registry: ignore XdgActivationV1);

    impl ActivationToken {
        pub fn activate(self, window: &(impl HasDisplayHandle + HasWindowHandle + ?Sized)) {
            let (Ok(display), Ok(surface)) = (window.display_handle(), window.window_handle())
            else {
                return;
            };
            let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) =
                (display.as_raw(), surface.as_raw())
            else {
                return;
            };
            // SAFETY: 两个句柄来自同一个窗口。借用期间只在当前线程同步请求激活。
            unsafe { self.activate_surface(display.display, surface.surface) }
        }

        /// # Safety
        /// 两个指针必须是同一 libwayland 连接上的 wl_display 和 wl_surface，
        /// 且由调用方持有到函数返回。
        pub unsafe fn activate_surface(
            self,
            display: std::ptr::NonNull<std::ffi::c_void>,
            surface: std::ptr::NonNull<std::ffi::c_void>,
        ) {
            // SAFETY: 外部连接只借用到本函数返回。所有派生对象都在此之前释放。
            let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast()) };
            let connection = Connection::from_backend(backend);
            // SAFETY: 调用方保证 surface 仍是该连接上有效的 wl_surface。
            let Ok(id) =
                (unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast()) })
            else {
                return;
            };
            let Ok(surface) = WlSurface::from_id(&connection, id) else {
                return;
            };
            self.send(&connection, &surface);
        }

        fn send(self, connection: &Connection, surface: &WlSurface) {
            let Ok((globals, queue)) = registry_queue_init::<Registry>(connection) else {
                return;
            };
            if let Ok(manager) = globals.bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ()) {
                manager.activate(self.0, surface);
                manager.destroy();
            }
            globals.destroy();
            let _ = connection.flush();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
