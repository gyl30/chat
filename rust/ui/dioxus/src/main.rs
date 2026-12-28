#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod chat;
mod directory;
mod tools;

use chat::Conversation;
use chat_ui_core::{
    Action, Chat, State,
    theme::{Preference, css},
};
use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
use dioxus::prelude::*;
use directory::Directory;
use std::time::Duration;
use tools::Tools;

fn main() {
    let scale = f64::from(chat_ui_core::UiScale::factor());
    let window = WindowBuilder::new()
        .with_title("Chat · Dioxus")
        .with_inner_size(LogicalSize::new(1080. * scale, 740. * scale))
        .with_min_inner_size(LogicalSize::new(780. * scale, 540. * scale));
    let config = Config::new()
        .with_disable_dma_buf_on_wayland(false)
        .with_window(window)
        .with_menu(None)
        .with_navigation_handler(|_| false);
    LaunchBuilder::desktop().with_cfg(config).launch(app);
}

#[derive(Default)]
struct Editor {
    text: String,
    revision: u64,
}

#[derive(Clone, Copy)]
struct Client {
    chat: CopyValue<Chat>,
    state: Signal<State>,
    directory: Signal<bool>,
    editor: CopyValue<Editor>,
}

impl Client {
    fn new() -> Self {
        let chat = Chat::new();
        Self {
            state: Signal::new(chat.state().clone()),
            chat: CopyValue::new(chat),
            directory: Signal::new(false),
            editor: CopyValue::new(Editor::default()),
        }
    }

    fn publish(mut self) {
        let chat = self.chat.read();
        let next = chat.state();
        if self.state.peek().active != next.active || next.user == 0 {
            self.directory.set(false);
        }
        // 编辑时不回写 DOM。仅切换、清空或恢复草稿时重建输入框。
        let mut editor = self.editor.write();
        if editor.text != next.draft {
            editor.text.clone_from(&next.draft);
            editor.revision += 1;
        }
        self.state.set(next.clone());
    }

    fn edit(mut self, id: i64, text: String) {
        if self.chat.write().dispatch(Action::Edit {
            id,
            text: text.clone(),
        }) {
            self.editor.write().text = text;
        }
    }

    fn dispatch(mut self, action: Action) -> bool {
        let accepted = self.chat.write().dispatch(action);
        self.publish();
        accepted
    }

    fn open(mut self, id: i64) {
        if self.dispatch(Action::Open { id }) {
            self.directory.set(false);
        }
    }
}

fn app() -> Element {
    let mut client = use_context_provider(Client::new);
    use dioxus::desktop::{
        WindowCloseBehaviour, WindowEvent, tao::event::Event, use_window, use_wry_event_handler,
    };
    let win = use_window();
    use_hook({
        let window = win.clone();
        move || window.set_zoom_level(f64::from(chat_ui_core::UiScale::factor()))
    });
    let on_close = win.clone();
    use_wry_event_handler(move |event, _| {
        if let Event::WindowEvent {
            window_id,
            event: WindowEvent::CloseRequested,
            ..
        } = event
            && *window_id == on_close.id()
        {
            on_close.set_close_behavior(if client.chat.read().close_policy().hide_on_close() {
                WindowCloseBehaviour::WindowHides
            } else {
                WindowCloseBehaviour::WindowCloses
            });
        }
    });
    let preference = use_context_provider(|| Signal::new(Preference::load()));
    let stylesheet = use_memo(move || css::theme_rules(preference()).join("\n"));
    use_future(move || async move {
        let mut keys = document::eval(concat!(
            include_str!("../../tauri/web/shortcuts.js"),
            "bindChatActions(action => dioxus.send(action)); await dioxus.recv();"
        ));
        while let Ok(action) = keys.recv::<Action>().await {
            if matches!(action, Action::ToolZoom { .. } | Action::ToolStroke { .. }) {
                client.dispatch(action);
            } else if client.state.peek().tools.title.is_empty() {
                let escape = matches!(action, Action::Escape);
                let reply = matches!(action, Action::QuickReply { .. });
                if client.dispatch(action) && reply {
                    document::eval("document.getElementById('draft')?.focus()");
                }
                if escape && client.state.peek().active == 0 {
                    document::eval("document.getElementById('room-search')?.focus()");
                }
            }
        }
    });
    use_future(move || {
        let win = win.clone();
        async move {
            let mut dirty = false;
            loop {
                tokio::time::sleep(Duration::from_millis(140)).await;
                dirty |= client.chat.write().poll();
                // 隐藏时 WebKit 可能暂停确认渲染，暂缓发布界面变化，保留网络轮询。
                if dirty && win.is_visible() {
                    client.publish();
                    dirty = false;
                }
                match client.chat.write().window_action() {
                    Some(chat_ui_core::WindowAction::Show(token)) => {
                        win.set_visible(true);
                        win.set_minimized(false);
                        win.set_focus();
                        if let Some(token) = token {
                            token.activate(&*win.window);
                        }
                    }
                    Some(chat_ui_core::WindowAction::Quit) => {
                        win.set_close_behavior(WindowCloseBehaviour::WindowCloses);
                        win.close();
                    }
                    None => {}
                }
            }
        }
    });
    let state = client.state.read();
    rsx! {
        style { {include_str!("../../tauri/web/style.css")} }
        style { "{stylesheet}" }
        div { class: "app",
            if !state.notice.is_empty() {
                div { class: "bar notice", role: "alert",
                    span { "{state.notice}" }
                    button { class: "quiet", onclick: move |_| { client.dispatch(Action::Dismiss); }, "关闭" }
                }
            }
            if state.user == 0 {
                Login {}
            } else {
                main { class: "workspace", hidden: !state.tools.title.is_empty(),
                    div { class: "app-title",
                        strong { "Chat" }
                        span { if state.online { "在线" } else { "正在重连…" } }
                    }
                    Sidebar {}
                    if (client.directory)() {
                        Directory {}
                    } else {
                        Conversation { key: "{state.active}" }
                    }
                }
                if !state.tools.title.is_empty() {
                    Tools { key: "{state.tools.generation}" }
                }
            }
        }
    }
}

#[component]
fn Login() -> Element {
    let client: Client = use_context();
    let state = client.state.read();
    let mut server = use_signal(|| state.server.clone());
    let mut username = use_signal(|| state.username.clone());
    let mut password = use_signal(String::new);
    let connecting = state.connecting;
    let mut login_username = use_signal(|| None::<String>);
    let registering = login_username.read().is_some();
    let mut password_field = use_signal(|| None::<std::rc::Rc<MountedData>>);
    let mut account_field = use_signal(|| None::<std::rc::Rc<MountedData>>);
    let mut confirmation = use_signal(String::new);
    let login = move || {
        if !client.state.peek().connecting {
            client.dispatch(Action::Login {
                server: server(),
                username: username(),
                password: password(),
                confirmation: registering.then(&*confirmation),
            });
        }
    };
    rsx! {
        main { class: "entry",
            form {
                class: "login",
                onsubmit: move |event| {
                    event.prevent_default();
                    login();
                },
                h1 { "Chat" }
                label { "服务器"
                    input {
                        initial_value: "{state.server}", required: true, disabled: connecting,
                        oninput: move |event| server.set(event.value()),
                    }
                }
                if !registering && !state.recent_accounts.is_empty() {
                    select {
                        aria_label: "最近账号", disabled: connecting, value: "",
                        onchange: move |event| {
                            if !event.value().is_empty() {
                                username.set(event.value());
                                password.set(String::new());
                                if let Some(field) = password_field() {
                                    spawn(async move { let _ = field.set_focus(true).await; });
                                }
                            }
                        },
                        option { value: "", "最近账号" }
                        for account in &state.recent_accounts {
                            option { value: "{account}", "{account}" }
                        }
                    }
                }
                label { "账号"
                    input {
                        value: "{username}", required: true,
                        onmounted: move |event| async move {
                            account_field.set(Some(event.data()));
                            let _ = event.set_focus(true).await;
                        },
                        disabled: connecting, autocomplete: "username",
                        oninput: move |event| username.set(event.value()),
                    }
                }
                label { "密码"
                    input {
                        r#type: "password", disabled: connecting,
                        value: "{password}",
                        onmounted: move |event| password_field.set(Some(event.data())),
                        autocomplete: if registering { "new-password" } else { "current-password" },
                        placeholder: if registering { "请输入密码" } else { "留空可恢复已有会话" },
                        oninput: move |event| password.set(event.value()),
                    }
                }
                if registering {
                    label { "确认密码"
                        input {
                            r#type: "password", disabled: connecting, autocomplete: "new-password",
                            value: "{confirmation}", oninput: move |event| confirmation.set(event.value()),
                        }
                    }
                }
                div { class: "bar",
                    button { disabled: connecting, if connecting { "连接中…" } else if registering { "创建账号" } else { "登录" } }
                    button {
                        class: "quiet", r#type: "button", disabled: connecting,
                        onclick: move |_| {
                            password.set(String::new());
                            confirmation.set(String::new());
                            let previous = login_username.write().take();
                            if let Some(previous) = previous {
                                username.set(previous);
                            } else {
                                login_username.set(Some(std::mem::take(&mut *username.write())));
                            }
                            client.dispatch(Action::Dismiss);
                            if let Some(field) = account_field() {
                                spawn(async move { let _ = field.set_focus(true).await; });
                            }
                        },
                        if registering { "返回登录" } else { "注册" }
                    }
                }
            }
        }
    }
}

fn avatar(initial: &str, index: usize) -> Element {
    rsx! {
        span { class: "avatar", aria_hidden: "true", background_color: "var(--avatar-{index})", "{initial}" }
    }
}

#[component]
fn Sidebar() -> Element {
    let mut client: Client = use_context();
    let state = client.state.read();
    let mut preference: Signal<Preference> = use_context();
    rsx! {
        aside {
            header { class: "bar sidebar-tools",
                details { class: "account",
                    summary { class: "menu", title: "主菜单", aria_label: "主菜单" }
                    div { class: "actions",
                        strong { class: "identity", "{state.username}" }
                        label { "外观主题"
                            select {
                                value: "{preference().index()}",
                                onchange: move |event| {
                                    if let Ok(index) = event.value().parse::<usize>()
                                        && let Some(&mode) = Preference::ALL.get(index) {
                                            preference.set(mode);
                                            if let Err(e) = mode.save() {
                                                client.state.write().notice = format!("无法保存主题：{e}");
                                            }
                                        }
                                },
                                for mode in Preference::ALL {
                                    option { value: "{mode.index()}", selected: mode == preference(), "{mode}" }
                                }
                            }
                        }
                        button { onclick: move |_| { client.dispatch(Action::Tools); }, "工具" }
                        button { onclick: move |_| { client.dispatch(Action::Refresh); }, "刷新会话" }
                        button { onclick: move |_| { client.dispatch(Action::Logout); }, "退出登录" }
                    }
                }
                label { class: "grow room-filter",
                    input {
                        id:"room-search", r#type: "search", placeholder: "搜索",
                        onkeydown: move |e| {
                            let key=match e.key(){Key::Enter=>"enter",Key::ArrowUp=>"up",Key::ArrowDown=>"down",_=>return};
                            e.prevent_default();
                            client.dispatch(Action::SearchKey{key:key.into()});
                        }, aria_label: "搜索会话", autocomplete: "off",
                        oninput: move |event| { client.dispatch(Action::FilterRooms { query: event.value() }); },
                    }
                }
                button {
                    class: "discover", title: "发现公开频道", aria_label: "发现公开频道",
                    onclick: move |_| {
                        client.directory.set(true);
                        client.dispatch(Action::Discover { query: String::new() });
                    },
                }
            }
            nav { class: "scroll", aria_label: "会话",
                if state.rooms.is_empty() {
                    div { class: "empty", "暂无会话" }
                } else if state.sidebar.is_empty() {
                    div { class: "empty", "没有匹配的会话" }
                }
                for room in &state.sidebar {
                    {
                        let id = room.id;
                        let key=room.key.clone();
                        rsx! {
                            button {
                                key: "{key}", "data-room-key":"{key}",
                                class: "room bar",
                                class: if room.selected || (id>0 && id == state.active) { "active" },
                                onclick: move |_| { if client.dispatch(Action::Sidebar{key:key.clone()}) {client.directory.set(false);} },
                                span { class: "room-avatar",
                                    {avatar(&room.initial, room.avatar_index)}
                                    if room.peer_online {
                                        span { class: "peer-online", role: "img", aria_label: "在线" }
                                    }
                                }
                                div { class: "grow",
                                    strong { "{room.title}" }
                                    small {
                                        if !room.preview.is_empty() { "{room.preview}" }
                                        else if room.channel { "频道" }
                                    }
                                }
                                div { class: "room-meta",
                                    time { "{room.time}" }
                                    if !room.unread_label.is_empty() { b { "{room.unread_label}" } }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn TextForm(
    class: &'static str,
    placeholder: &'static str,
    label: &'static str,
    submit: Callback<String, bool>,
) -> Element {
    let mut revision = use_signal(|| 0_u64);
    rsx! {
        form {
            class,
            onsubmit: move |event| {
                event.prevent_default();
                if let Some(FormValue::Text(value)) = event.get_first("text")
                    && submit.call(value)
                {
                    revision += 1;
                }
            },
            {rsx! {
                input {
                    key: "{revision}",
                    name: "text", aria_label: placeholder, placeholder, autocomplete: "off",
                    onmounted: move |event| async move {
                        if revision() > 0 { let _ = event.set_focus(true).await; }
                    },
                }
            }}
            button { "{label}" }
        }
    }
}
