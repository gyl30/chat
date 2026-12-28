use super::WindowAction;
use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuEventHandler, MenuItem},
};

// NSStatusItem 和 Windows 的消息窗口必须由创建它们的界面线程持有。
// Chat 可由后台任务访问，不能把 !Send 的图标放进 Chat。
thread_local! {
    static TRAY: RefCell<State> = const { RefCell::new(State::Off) };
}

enum State {
    Off,
    Unavailable,
    Ready(Tray),
}

pub(super) fn poll(logged_in: bool) -> (bool, Option<WindowAction>) {
    TRAY.with_borrow_mut(|state| {
        if !logged_in {
            *state = State::Off;
        } else if matches!(state, State::Off) {
            *state = if cfg!(test) || std::env::var_os("CHAT_DISABLE_SYSTEM_TRAY").is_some() {
                State::Unavailable
            } else {
                match Tray::create() {
                    Ok(tray) => State::Ready(tray),
                    Err(error) => {
                        eprintln!("无法创建系统托盘：{error}");
                        State::Unavailable
                    }
                }
            };
        }
        match state {
            State::Ready(tray) => (true, tray.action()),
            _ => (false, None),
        }
    })
}

struct Tray {
    icon: TrayIcon,
    selected: Arc<Mutex<Option<WindowAction>>>,
    previous: Option<MenuEventHandler>,
}

impl Tray {
    fn create() -> Result<Self, Box<dyn std::error::Error>> {
        let image =
            image::load_from_memory(include_bytes!("../../../../qt/resources/app/chat.ico"))?
                .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
                .into_rgba8();
        let show = MenuItem::new("显示 Chat", true, None);
        let quit = MenuItem::new("退出 Chat", true, None);
        let menu = Menu::with_items(&[&show, &quit])?;
        let icon = TrayIconBuilder::new()
            .with_icon(Icon::from_rgba(image.into_raw(), 32, 32)?)
            .with_tooltip("Chat")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;

        // Tauri 已经注册了全局菜单处理器。只截获本次登录创建的两个菜单项。
        let previous = MenuEvent::set_event_handler(None);
        let forward = previous.clone();
        let show = show.id().clone();
        let quit = quit.id().clone();
        let selected = Arc::new(Mutex::new(None));
        let pending = selected.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            if event.id == quit {
                *pending.lock().unwrap() = Some(WindowAction::Quit);
            } else if event.id == show {
                pending
                    .lock()
                    .unwrap()
                    .get_or_insert(WindowAction::Show(None));
            } else if let Some(handler) = &forward {
                handler(event);
            }
        })));
        Ok(Self {
            icon,
            selected,
            previous,
        })
    }

    fn action(&self) -> Option<WindowAction> {
        let mut selected = self.selected.lock().unwrap().take();
        for event in TrayIconEvent::receiver().try_iter() {
            if event.id() == self.icon.id()
                && matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } | TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    }
                )
            {
                selected.get_or_insert(WindowAction::Show(None));
            }
        }
        selected
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        MenuEvent::set_event_handler(self.previous.take());
    }
}
