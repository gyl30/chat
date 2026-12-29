#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chat_ui_core::{
    Action, Chat,
    theme::{Preference, css},
};
use serde_json::Value;
use std::sync::Mutex;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

struct Model {
    chat: Chat,
    pending_render: bool,
}

#[tauri::command]
fn update(
    chat: tauri::State<'_, Mutex<Model>>,
    action: Option<Value>,
    active: Option<String>,
) -> Result<(bool, Option<Value>), &'static str> {
    let action = action
        .map(serde_json::from_value::<Action>)
        .transpose()
        .map_err(|_| "操作无效")?;
    let active = active
        .map(|id| id.parse::<i64>().map_err(|_| "会话编号无效"))
        .transpose()?;
    let mut model = chat.lock().map_err(|_| "无法读取聊天状态")?;
    let Model {
        chat,
        pending_render,
    } = &mut *model;
    let accepted = match action {
        // 页面与 Rust 之间有异步间隔，不能把旧会话的操作发给新会话。
        Some(
            Action::Send { .. }
            | Action::Unsubscribe
            | Action::DeleteChannel
            | Action::History
            | Action::Newer
            | Action::Latest
            | Action::GoBack
            | Action::Unpin { .. }
            | Action::Escape
            | Action::EditLast
            | Action::QuickReply { .. }
            | Action::ReplyTo { .. }
            | Action::Markdown
            | Action::Attach
            | Action::Insert { .. }
            | Action::Emoji
            | Action::Mention
            | Action::PastePicture
            | Action::Capture,
        ) if active != Some(chat.state().active) => false,
        Some(
            action @ (Action::Edit { .. }
            | Action::ToolInput { .. }
            | Action::Seen { .. }
            | Action::Viewport { .. }),
        ) => {
            return Ok((chat.dispatch(action), None));
        }
        Some(action) => chat.dispatch(action),
        None if !chat.poll() && !*pending_render && active.is_some() => return Ok((false, None)),
        None => false,
    };
    *pending_render = false;
    Ok((accepted, Some(serde_json::json!(chat.state()))))
}

#[tauri::command]
fn stroke_preview(
    chat: tauri::State<'_, Mutex<Model>>,
    generation: i32,
    points: Vec<[f32; 2]>,
) -> Option<String> {
    let sketch = {
        let model = chat.lock().ok()?;
        let page = &model.chat.state().tools;
        if page.generation != generation || page.busy {
            return None;
        }
        page.sketch?
    };
    Some(sketch.uri(&points))
}

#[tauri::command]
fn picture(chat: tauri::State<'_, Mutex<Model>>, message: String) -> Option<String> {
    let image = chat
        .lock()
        .ok()?
        .chat
        .thumbnail(message.parse().ok()?)?
        .clone();
    Some(image.uri().to_owned())
}

#[tauri::command]
fn appearance(index: Option<usize>) -> Result<Value, String> {
    let mode = match index {
        None => Preference::load(),
        Some(index) => {
            let mode = *Preference::ALL.get(index).ok_or("无效的主题")?;
            mode.save().map_err(|e| format!("无法保存主题：{e}"))?;
            mode
        }
    };
    Ok(serde_json::json!({
        "labels": Preference::ALL.map(Preference::label),
        "index": mode.index(),
        "rules": css::theme_rules(mode),
    }))
}

fn poll_window(window: &tauri::WebviewWindow) {
    let action = {
        let chat = window.state::<Mutex<Model>>();
        let Ok(mut chat) = chat.lock() else { return };
        let Model {
            chat,
            pending_render,
        } = &mut *chat;
        if chat.window_hidden() {
            *pending_render |= chat.poll();
        }
        chat.window_action()
    };
    match action {
        Some(chat_ui_core::WindowAction::Show(token)) => {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
            if let Some(token) = token {
                token.activate(window);
            }
        }
        Some(chat_ui_core::WindowAction::Quit) => {
            window.app_handle().exit(0);
        }
        None => {}
    }
}

fn main() {
    tauri::Builder::default()
        .manage(Mutex::new(Model {
            chat: Chat::new(),
            pending_render: false,
        }))
        .invoke_handler(tauri::generate_handler![
            update,
            appearance,
            picture,
            stroke_preview
        ])
        .setup(|app| {
            let scale = f64::from(chat_ui_core::UiScale::factor());
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Chat · Tauri")
                .inner_size(1080.0 * scale, 740.0 * scale)
                .min_inner_size(780.0 * scale, 540.0 * scale)
                .on_navigation(|url| {
                    matches!(
                        (url.scheme(), url.host_str()),
                        ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
                    )
                })
                .build()?;
            if scale != 1.0 {
                window.set_zoom(scale)?;
            }
            let policy = app
                .state::<Mutex<Model>>()
                .lock()
                .unwrap()
                .chat
                .close_policy();
            let main = window.clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event
                    && policy.hide_on_close()
                    && main.hide().is_ok()
                {
                    api.prevent_close();
                }
            });
            // WebKit 可以挂起隐藏页面的计时器，窗口唤回由原生事件循环处理。
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_millis(180)).await;
                    let main = window.clone();
                    let (done, wait) = tokio::sync::oneshot::channel();
                    if window
                        .run_on_main_thread(move || {
                            poll_window(&main);
                            let _ = done.send(());
                        })
                        .is_err()
                        || wait.await.is_err()
                    {
                        break;
                    }
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("无法启动 Tauri 窗口");
}
