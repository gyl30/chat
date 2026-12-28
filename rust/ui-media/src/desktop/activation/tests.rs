use super::ActivationToken;
use std::{
    os::unix::net::UnixStream,
    ptr::NonNull,
    sync::Arc,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch as ClientDispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_compositor::WlCompositor, wl_registry, wl_surface::WlSurface},
};
use wayland_protocols::xdg::activation::v1::server::xdg_activation_v1::{self, XdgActivationV1};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
    protocol::{wl_compositor, wl_fixes, wl_surface},
};

#[derive(Default)]
struct Compositor {
    activated: Vec<(String, u32)>,
}

impl<I: Resource + 'static> GlobalDispatch<I, ()> for Compositor
where
    Self: Dispatch<I, ()>,
{
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<I>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_compositor::WlCompositor,
        request: wl_compositor::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_compositor::Request::CreateSurface { id } = request {
            init.init(id, ());
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_surface::WlSurface,
        _: wl_surface::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<wl_fixes::WlFixes, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_fixes::WlFixes,
        request: wl_fixes::Request,
        _: &(),
        handle: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let wl_fixes::Request::DestroyRegistry { registry } = request {
            handle
                .backend_handle()
                .destroy_object::<Self>(&registry.id())
                .unwrap();
        }
    }
}

impl Dispatch<XdgActivationV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &XdgActivationV1,
        request: xdg_activation_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let xdg_activation_v1::Request::Activate { token, surface } = request {
            state.activated.push((token, surface.id().protocol_id()));
        }
    }
}

struct Window;
impl ClientDispatch<wl_registry::WlRegistry, GlobalListContents> for Window {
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
wayland_client::delegate_noop!(Window: ignore WlCompositor);
wayland_client::delegate_noop!(Window: ignore WlSurface);

#[test]
fn activation_uses_the_current_connection_and_releases_protocol_objects() {
    for fixes in [false, true] {
        let (server, client) = UnixStream::pair().unwrap();
        let mut display = Display::<Compositor>::new().unwrap();
        let mut handle = display.handle();
        handle.create_global::<Compositor, wl_compositor::WlCompositor, _>(1, ());
        handle.create_global::<Compositor, XdgActivationV1, _>(1, ());
        if fixes {
            handle.create_global::<Compositor, wl_fixes::WlFixes, _>(1, ());
        }
        let peer = handle.insert_client(server, Arc::new(())).unwrap().id();
        let backend = handle.backend_handle();
        let client_id = peer.clone();
        let worker = std::thread::spawn(move || {
            let mut state = Compositor::default();
            let deadline = Instant::now() + Duration::from_secs(5);
            while handle
                .backend_handle()
                .get_client_data(client_id.clone())
                .is_ok()
            {
                assert!(Instant::now() < deadline, "窗口关闭后连接没有释放");
                display.dispatch_clients(&mut state).unwrap();
                display.flush_clients().unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
            state.activated
        });
        let connection = Connection::from_socket(client).unwrap();
        let (globals, queue) = registry_queue_init::<Window>(&connection).unwrap();
        let compositor: WlCompositor = globals.bind(&queue.handle(), 1..=1, ()).unwrap();
        globals.destroy();
        let mut expected = Vec::new();
        for index in 0..3 {
            let surface = compositor.create_surface(&queue.handle(), ());
            let token = format!("synthetic-{fixes}-{index}");
            expected.push((token.clone(), surface.id().protocol_id()));
            // SAFETY: 连接和它创建的 surface 在调用后仍存活。
            unsafe {
                ActivationToken::new(token).unwrap().activate_surface(
                    NonNull::new(connection.backend().display_ptr().cast()).unwrap(),
                    NonNull::new(surface.id().as_ptr().cast()).unwrap(),
                )
            }
            surface.destroy();
            connection.roundtrip().unwrap();
            let mut interfaces = Vec::new();
            backend
                .with_all_objects_for(peer.clone(), |id| interfaces.push(id.interface().name))
                .unwrap();
            eprintln!("fixes={fixes}, activation={index}, objects={interfaces:?}");
            assert!(!interfaces.contains(&"xdg_activation_v1"));
            assert!(!interfaces.contains(&"wl_fixes"));
            if fixes {
                assert!(!interfaces.contains(&"wl_registry"));
            }
        }
        drop(queue);
        drop(connection);
        assert_eq!(worker.join().unwrap(), expected);
        assert!(backend.get_client_data(peer).is_err());
    }
}
