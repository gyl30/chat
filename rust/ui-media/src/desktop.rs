//! 这里只决定何时显示、隐藏或退出窗口，由界面在自身的事件循环中执行。
use crate::{
    notifications::Notices,
    preferences::{self, qt},
};

mod activation;
pub use activation::ActivationToken;
#[cfg(target_os = "linux")]
mod outline;
#[cfg(target_os = "linux")]
pub use outline::{menu_shadows, round_window};

#[derive(Debug, PartialEq, Eq)]
pub enum WindowAction {
    Show(Option<ActivationToken>),
    Quit,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Close {
    #[default]
    Exit,
    ToTray,
    Hidden,
}

impl Close {
    fn hide(&mut self) -> bool {
        if *self == Self::Exit {
            return false;
        }
        *self = Self::Hidden;
        true
    }

    fn update(&mut self, allowed: bool, action: Option<WindowAction>) -> Option<WindowAction> {
        let restore = *self == Self::Hidden && !allowed;
        if !allowed || action == Some(WindowAction::Quit) {
            *self = Self::Exit;
        } else if *self != Self::Hidden || action.is_some() {
            *self = Self::ToTray;
        }
        action.or(restore.then_some(WindowAction::Show(None)))
    }
}

const FILE: &str = "close-to-tray.json";
/// 桌面环境据此把窗口和通知对应到应用。
pub const APPLICATION: &str = "io.github.gyl30.Chat";

/// 托盘图标，像素按 RGBA 排列。
pub struct TrayIcon {
    pub side: u32,
    pub pixels: Vec<u8>,
}

pub struct Desktop {
    close: Close,
    enabled: bool,
    available: bool,
    #[cfg(target_os = "linux")]
    tray: Option<linux::Tray>,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            close: Close::default(),
            enabled: preferences::load(FILE)
                .unwrap_or_else(|_| qt::text("window/close_behavior").as_deref() == Some("tray")),
            available: false,
            #[cfg(target_os = "linux")]
            tray: None,
        }
    }
}

impl Desktop {
    pub fn hidden(&self) -> bool {
        self.close == Close::Hidden
    }

    /// 允许收进托盘时记为已隐藏，否则应退出程序。
    pub fn hide_on_close(&mut self) -> bool {
        self.close.hide()
    }

    /// 当前桌面是否有可用的系统托盘。
    pub fn tray_available(&self) -> bool {
        self.available
    }

    pub fn close_to_tray(&self) -> bool {
        self.enabled
    }

    pub fn set_close_to_tray(&mut self, value: bool) -> std::io::Result<()> {
        preferences::save(FILE, value)?;
        self.enabled = value;
        Ok(())
    }

    pub fn poll(
        &mut self,
        logged_in: bool,
        notices: &Notices,
        icon: impl FnOnce() -> TrayIcon,
    ) -> Option<WindowAction> {
        #[cfg(target_os = "linux")]
        let (available, command) = if logged_in {
            let start = || linux::Tray::start(icon());
            self.tray.get_or_insert_with(start).poll()
        } else {
            self.tray = None;
            (false, None)
        };
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        let (available, command) = native::poll(logged_in);
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
        let (available, command) = (false, None);
        self.available = available;
        let activated = if logged_in {
            notices.take_activation()
        } else {
            None
        };
        self.close
            .update(available && self.enabled, command.or(activated))
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod native;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use ksni::{TrayMethods, menu::StandardItem};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use tokio::sync::oneshot;

    #[derive(Default)]
    struct Signals {
        registered: AtomicBool,
        available: AtomicBool,
        pending: Mutex<Option<WindowAction>>,
        quit: AtomicBool,
    }

    struct Icon(Arc<Signals>, TrayIcon);

    impl Drop for Icon {
        fn drop(&mut self) {
            self.0.available.store(false, Ordering::Release);
        }
    }

    impl ksni::Tray for Icon {
        fn id(&self) -> String {
            "chat".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let TrayIcon { side, pixels } = &self.1;
            let argb = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[r, g, b, a]| [a, r, g, b])
                .collect();
            vec![ksni::Icon {
                width: *side as i32,
                height: *side as i32,
                data: argb,
            }]
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "Chat".into(),
                ..Default::default()
            }
        }
        fn title(&self) -> String {
            "Chat".into()
        }
        fn activate(&mut self, _: i32, _: i32, token: Option<String>) {
            *self.0.pending.lock().unwrap() =
                Some(WindowAction::Show(token.and_then(ActivationToken::new)));
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            vec![
                StandardItem {
                    label: "显示 Chat".into(),
                    activate: Box::new(|icon: &mut Self, _| {
                        icon.activate(0, 0, None);
                    }),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "退出 Chat".into(),
                    activate: Box::new(|icon: &mut Self, _| {
                        icon.0.quit.store(true, Ordering::Release)
                    }),
                    ..Default::default()
                }
                .into(),
            ]
        }
        fn tray_available(&self) {
            self.0.available.store(true, Ordering::Release);
        }
        fn tray_unavailable(&self, _: ksni::Error) -> bool {
            self.0.available.store(false, Ordering::Release);
            true
        }
    }

    pub(super) struct Tray {
        signals: Arc<Signals>,
        _stop: oneshot::Sender<()>,
    }

    impl Tray {
        pub fn start(icon: TrayIcon) -> Self {
            let (tx, rx) = oneshot::channel();
            let signals = Arc::new(Signals::default());
            if !cfg!(test)
                && std::env::var_os("CHAT_DISABLE_SYSTEM_TRAY").is_none()
                && let Some(rt) = super::runtime()
            {
                let state = signals.clone();
                rt.spawn(async move {
                    // 首次注册成功时 ksni 不触发 tray_available，注册未完成前不可隐藏。
                    state.available.store(true, Ordering::Release);
                    let icon = Icon(state.clone(), icon);
                    let handle = icon.assume_sni_available(true).spawn().await;
                    if let Ok(handle) = handle {
                        state.registered.store(true, Ordering::Release);
                        let _ = rx.await;
                        handle.shutdown().await;
                    }
                });
            }
            Self { signals, _stop: tx }
        }

        pub fn poll(&self) -> (bool, Option<WindowAction>) {
            let command = if self.signals.quit.swap(false, Ordering::AcqRel) {
                Some(WindowAction::Quit)
            } else {
                self.signals.pending.lock().unwrap().take()
            };
            (
                self.signals.registered.load(Ordering::Acquire)
                    && self.signals.available.load(Ordering::Acquire),
                command,
            )
        }
    }
}

/// 系统是否要求减少动态效果，桌面不支持这一设置时为 false。
#[cfg(target_os = "linux")]
pub async fn prefers_reduced_motion() -> bool {
    async fn read() -> zbus::Result<bool> {
        let bus = zbus::Connection::session().await?;
        let reply = bus
            .call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Settings"),
                "ReadOne",
                &("org.freedesktop.appearance", "reduced-motion"),
            )
            .await?;
        let value = reply.body().deserialize::<zbus::OwnedVariant>()?;
        Ok(u32::try_from(value).is_ok_and(|value| value == 1))
    }
    let Some(runtime) = runtime() else {
        return false;
    };
    runtime
        .spawn(read())
        .await
        .is_ok_and(|read| read.unwrap_or(false))
}

#[cfg(not(target_os = "linux"))]
pub async fn prefers_reduced_motion() -> bool {
    false
}

#[cfg(target_os = "linux")]
pub(crate) fn runtime() -> Option<&'static tokio::runtime::Runtime> {
    static RUNTIME: std::sync::OnceLock<Option<tokio::runtime::Runtime>> =
        std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("chat-desktop-bus")
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn losing_the_host_restores_only_a_hidden_window() {
        let mut close = Close::default();
        assert!(!close.hide());
        assert_eq!(close.update(true, None), None);
        assert_eq!(close.update(false, None), None);
        close.update(true, None);
        assert!(close.hide());
        assert_eq!(close.update(false, None), Some(WindowAction::Show(None)));
        assert_eq!(close.update(false, None), None);
        assert!(!close.hide());
        close.update(true, None);
        assert!(close.hide());
        assert_eq!(
            close.update(true, Some(WindowAction::Quit)),
            Some(WindowAction::Quit)
        );
        assert!(!close.hide());
    }
}
