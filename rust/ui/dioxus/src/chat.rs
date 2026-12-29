use crate::{Client, avatar};
use chat_ui_core::{Action, Receipt};
use dioxus::prelude::*;
use std::time::Duration;

#[component]
pub fn Conversation() -> Element {
    let client: Client = use_context();
    let state = client.state.read();
    let mut confirm = use_signal(|| false);
    let owner = state.owner;
    let id = state.active;
    let revision = client.editor.read().revision;
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if !confirm() && client.state.peek().tools.title.is_empty() {
                report_visible(client).await;
            }
        }
    });
    rsx! {
        section {
            header { class: "bar room-title",
                if id != 0 { {avatar(&state.initial, state.avatar_index)} }
                div { class: "grow",
                    h2 { if state.title.is_empty() { "请选择会话" } else { "{state.title}" } }
                    small { "{state.subtitle}" }
                }
                if !state.selected.is_empty() {
                    button { class:"quiet", onclick:move |_|{client.dispatch(Action::SelectionMenu);}, "已选 {state.selected.len()}" }
                }
                if state.can_go_back {
                    button {class:"quiet",onclick:move |_|{client.dispatch(Action::GoBack);},"返回"}
                }
                if state.more_newer || state.can_go_back {
                    button {class:"quiet",onclick:move |_|{client.dispatch(Action::Latest);},"最新"}
                }
                if state.channel {
                    button {
                        class: "quiet", onclick: move |_| confirm.set(true), "频道设置"
                    }
                }
            }
            if let Some(pin) = &state.pin {
                { let message = pin.message;
                    rsx! {
                        div { class: "bar pin",
                            button { class: "quiet grow", disabled: !state.online,
                                onclick: move |_| { client.dispatch(Action::Locate { id, message }); },
                                "{pin.summary}"
                            }
                            if pin.can_unpin {
                                button { class: "quiet", disabled: !state.online,
                                    onclick: move |_| { client.dispatch(Action::Unpin { message }); },
                                    "取消置顶消息"
                                }
                            }
                        }
                    }
                }
            }
            if confirm() && state.channel {
                div { class: "bar confirm",
                    span { class: "grow", if owner { "确定永久删除此频道？" } else { "确定退订此频道？" } }
                    button { class: "quiet", onclick: move |_| confirm.set(false), "取消" }
                    button {
                        class: "danger",
                        onclick: move |_| {
                            confirm.set(false);
                            client.dispatch(if owner { Action::DeleteChannel } else { Action::Unsubscribe });
                        },
                        if owner { "删除频道" } else { "退订频道" }
                    }
                }
            }
            div { class: "scroll timeline wallpaper-{state.background.name()}", id: "timeline", "data-room": "{id}", "data-revision":"{state.anchor_revision}", "data-anchor":"{state.anchor}", "data-offset":"{state.anchor_offset}",
                onmounted: move |_| {
                    document::eval("document.querySelector('.room.active')?.scrollIntoView({block:'nearest'})");
                },
                div { class: "messages",
                    if state.more_history {
                        button {
                            class: "quiet center", onclick: move |_| { client.dispatch(Action::History); },
                            "加载更早消息"
                        }
                    }
                    if state.feed().next().is_none() {
                        div { class: "empty",
                            if state.active == 0 { "可在公开频道中订阅或创建频道" }
                            else if state.loading { "正在加载…" }
                            else { "暂无消息" }
                        }
                    }
                    for message in state.feed() {
                        article {
                            key: "{message.id}", "data-message": "{message.id}",
                            class: if message.mine { "mine" },
                            class: if message.attached { "attached" },
                            class: if state.selected.contains(&message.id) {"chosen"},
                            if state.first_unread==message.id { div {class:"day","未读消息"} }
                            if !message.day.is_empty() { div { class: "day", "{message.day}" } }
                            div { class: "message",
                                if message.show_avatar { {avatar(&message.initial, message.avatar_index)} }
                                div { class: "bubble",
                                    if message.reply_to>0 {
                                        {
                                            let target=message.reply_to;
                                            rsx! {button{class:"quiet quote-jump",onclick:move |_|{client.dispatch(Action::Locate{id,message:target});},"↩ 查看引用"}}
                                        }
                                    }
                                    if !message.heading.is_empty() { strong { class: "sender", "{message.heading}" } }
                                    if let Some(status) = message.picture {
                                        button { class: "picture", aria_label: "查看图片",
                                            onclick: {
                                                let message = message.id;
                                                move |event: MouseEvent| {
                                                    if event.modifiers().is_empty() {
                                                        client.dispatch(Action::OpenPicture { message });
                                                    }
                                                }
                                            },
                                            if let Some(image) = client.chat.read().thumbnail(message.id) {
                                                img { alt: "", src: image.uri() }
                                            } else {
                                                {status.hint()}
                                            }
                                        }
                                    }
                                    p {
                                        for run in &message.rich.runs {
                                            span {
                                                class: if run.style.bold { "bold" },
                                                class: if run.style.italic { "italic" },
                                                class: if run.style.code { "code" },
                                                class: if run.style.strike { "strike" },
                                                class: if run.style.quote { "quote" },
                                                if let Some(index) = run.style.link {
                                                    span {
                                                        role: "link",
                                                        tabindex: "0",
                                                        onclick: {
                                                            let id = message.id;
                                                            move |_| { client.dispatch(Action::ReviewLink {id, index}); }
                                                        },
                                                        "{run.text}"
                                                    }
                                                } else {
                                                    "{run.text}"
                                                }
                                            }
                                        }
                                        if !message.time.is_empty() || !message.activity.is_empty() || message.receipt.is_some() {
                                            time {
                                                {message.stamp().into_owned()}
                                                if let Some(receipt) = message.receipt {
                                                    {receipt_icon(receipt)}
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if state.more_newer {
                        button {class:"quiet center",onclick:move |_|{client.dispatch(Action::Newer);},"加载更新消息"}
                    }
                }
            }
            if state.writable && !state.reply_preview.is_empty() {
                div { class:"bar pin",
                    span { class:"grow", "{state.reply_preview}" }
                    button { class:"quiet", onclick:move |_| {
                        client.dispatch(Action::ReplyTo { message:0 });
                        document::eval("document.getElementById('draft')?.focus()");
                    }, "取消回复" }
                }
            }
            if state.writable {
                Composer { key: "{id}:{revision}", id }
            } else {
                p { class: "bottom hint", "{state.read_only_hint}" }
            }
        }
    }
}

fn receipt_icon(receipt: Receipt) -> Element {
    let (class, label, checks) = match receipt {
        Receipt::Sent => ("receipt", "已发送", "M5 5l3 3 5-6"),
        Receipt::Read => ("receipt read", "已读", "M0 5l3 3 5-6 M5 5l3 3 5-6"),
    };
    rsx! {
        svg { class, role: "img", "aria-label": label,
            path { d: checks }
        }
    }
}

#[component]
fn Composer(id: i64) -> Element {
    let client: Client = use_context();
    let state = client.state.read();
    let draft = use_hook(|| client.editor.read().text.clone());
    rsx! {
        form {
            class: "bar bottom",
            onsubmit: move |event| {
                event.prevent_default();
                if id == client.state.peek().active
                    && let Some(FormValue::Text(text)) = event.get_first("text")
                {
                    client.dispatch(Action::Send { text });
                }
            },
            textarea {
                rows: "1", "data-control-enter": if state.control_enter { "true" } else { "false" },
                id: "draft", name: "text", aria_label: "消息",
                placeholder: state.composer_hint(),
                initial_value: draft, autocomplete: "off",
                oninput: move |event| client.edit(id, event.value()),
                onmounted: move |_| {
                    // WebKit 聚焦新输入框会全选已有草稿，直接续写会覆盖全文。
                    let _ = dioxus::desktop::window().webview.evaluate_script(
                        r#"{
                            const input = document.getElementById("draft");
                            if (input) {
                                input.focus();
                                input.setSelectionRange(input.value.length, input.value.length);
                            }
                        }"#,
                    );
                },
            }
            button {r#type:"button", class:"quiet",aria_pressed:state.markdown,title:"Markdown",onclick:move |_|{client.dispatch(Action::Markdown);},"MD"}
            button {r#type:"button", class:"quiet",title:"插入表情","data-picker":"emoji","☺"}
            button {r#type:"button", class:"quiet",title:"提醒群成员","data-picker":"mention","@"}
            button {r#type:"button", class:"quiet",title:"文件与语音",onclick:move |_|{client.dispatch(Action::Attach);},"＋"}
            button { "发送" }
        }
    }
}

async fn report_visible(mut client: Client) {
    if client.state.peek().messages.is_empty() {
        return;
    };
    let id = client.state.peek().active;
    // 只执行编译进程序的固定脚本，回调返回 WebView 中实际显示的会话与消息编号。
    const CHECK: &str = concat!("(", include_str!("../../tauri/web/visible.js"), ")()");
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let window = dioxus::desktop::window();
    if window
        .webview
        .evaluate_script_with_callback(CHECK, move |result| {
            let _ = tx.try_send(result);
        })
        .is_ok()
        && let Some(result) = rx.recv().await
        && client.state.peek().tools.title.is_empty()
        && client.state.peek().active == id
    {
        let mut fields = result.trim_matches('"').split(':');
        if fields.next().and_then(|s| s.parse().ok()) != Some(id) {
            return;
        }
        let (Some(top), Some(offset), Some(bottom), Some(message)) = (
            fields.next().and_then(|s| s.parse().ok()),
            fields.next().and_then(|s| s.parse().ok()),
            fields.next().and_then(|s| s.parse().ok()),
            fields.next().and_then(|s| s.parse::<i64>().ok()),
        ) else {
            return;
        };
        let mut chat = client.chat.write();
        chat.dispatch(Action::Viewport {
            id,
            top,
            offset,
            bottom,
        });
        if message > 0 {
            chat.dispatch(Action::Seen { id, message });
        }
    }
}
