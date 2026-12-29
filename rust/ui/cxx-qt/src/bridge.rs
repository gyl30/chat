use chat_ui_core::{Action, Chat, theme::Preference};
use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use std::pin::Pin;

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("chat-cxx-qt/src/wayland.h");
        fn chat_set_wayland_token(token: &QString) -> bool;
        fn chat_wayland_display() -> usize;
        fn chat_wayland_surface() -> usize;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type ChatBridge = super::ChatBridgeRust;

        #[qinvokable]
        fn themes(self: &ChatBridge) -> QString;
        #[qinvokable]
        fn save_theme(self: &ChatBridge, index: i32) -> bool;
        #[qinvokable]
        fn snapshot(self: &ChatBridge) -> QString;
        #[qinvokable]
        fn stroke_preview(self: &ChatBridge, generation: i32, points: &QString) -> QString;
        #[qinvokable]
        fn picture(self: &ChatBridge, message: &QString) -> QString;
        #[qinvokable]
        fn poll(self: Pin<&mut ChatBridge>) -> bool;
        #[qinvokable]
        fn hide_on_close(self: &ChatBridge) -> bool;
        #[qinvokable]
        fn window_action(self: Pin<&mut ChatBridge>) -> QString;
        #[qinvokable]
        fn activate_window(self: Pin<&mut ChatBridge>);
        #[qinvokable]
        fn dispatch(self: Pin<&mut ChatBridge>, json: &QString) -> bool;
    }
}

pub struct ChatBridgeRust {
    chat: Chat,
    token: Option<chat_ui_core::ActivationToken>,
}

impl Default for ChatBridgeRust {
    fn default() -> Self {
        Self {
            chat: Chat::new(),
            token: None,
        }
    }
}

impl ffi::ChatBridge {
    fn themes(&self) -> QString {
        let data = serde_json::json!({
            "index": Preference::load().index(),
            "labels": Preference::ALL.map(Preference::label),
            "themes": Preference::ALL.map(|mode| mode.theme(false)),
            "system": Preference::System.index(),
            "dark": Preference::Dark.index(),
        });
        QString::from(&data.to_string())
    }

    fn save_theme(&self, index: i32) -> bool {
        Preference::ALL
            .get(index as usize)
            .is_some_and(|mode| mode.save().is_ok())
    }

    fn snapshot(&self) -> QString {
        QString::from(&serde_json::to_string(self.rust().chat.state()).expect("序列化聊天界面状态"))
    }

    fn stroke_preview(&self, generation: i32, points: &QString) -> QString {
        let page = &self.rust().chat.state().tools;
        if generation == page.generation
            && !page.busy
            && let Some(sketch) = page.sketch
            && let Ok(points) = serde_json::from_str::<Vec<[f32; 2]>>(&points.to_string())
        {
            return QString::from(&sketch.uri(&points));
        }
        QString::default()
    }

    fn picture(&self, message: &QString) -> QString {
        let message = message.to_string().parse().unwrap_or_default();
        let image = self.rust().chat.thumbnail(message);
        image.map_or_else(QString::default, |image| QString::from(image.uri()))
    }

    fn hide_on_close(&self) -> bool {
        self.rust().chat.close_policy().hide_on_close()
    }

    fn window_action(self: Pin<&mut Self>) -> QString {
        let mut this = self.rust_mut();
        QString::from(match this.chat.window_action() {
            Some(chat_ui_core::WindowAction::Show(token)) => {
                this.token = token;
                "show"
            }
            Some(chat_ui_core::WindowAction::Quit) => "quit",
            None => "",
        })
    }

    fn activate_window(self: Pin<&mut Self>) {
        #[cfg(target_os = "linux")]
        if let Some(token) = self.rust_mut().token.take() {
            use std::ptr::NonNull;
            if ffi::chat_set_wayland_token(&QString::from(token.as_str())) {
                return;
            }
            if let (Some(display), Some(surface)) = (
                NonNull::new(ffi::chat_wayland_display() as *mut _),
                NonNull::new(ffi::chat_wayland_surface() as *mut _),
            ) {
                // SAFETY: 只在 QML 显示主窗口之后同步调用，两个句柄均由当前 Qt 事件循环持有。
                unsafe { token.activate_surface(display, surface) }
            }
        }
    }

    fn poll(self: Pin<&mut Self>) -> bool {
        self.rust_mut().chat.poll()
    }

    fn dispatch(self: Pin<&mut Self>, json: &QString) -> bool {
        let Ok(action) = serde_json::from_str::<Action>(&json.to_string()) else {
            return false;
        };
        self.rust_mut().chat.dispatch(action)
    }
}
