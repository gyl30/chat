use crate::Client;
use chat_ui_core::{Action, ToolKind, ToolRow};
use dioxus::prelude::*;

#[component]
pub fn Tools() -> Element {
    let client: Client = use_context();
    let state = client.state.read();
    let page = &state.tools;
    let generation = page.generation;
    let busy = page.busy;
    rsx! {
        main { class: "tool-page", aria_labelledby: "tool-title",
            header { class: "bar",
                button {
                    class: "quiet", id: "tool-back",
                    onclick: move |_| { client.dispatch(Action::ToolBack { generation }); },
                    "返回"
                }
                h2 {
                    class: "grow", id: "tool-title", tabindex: "-1",
                    onmounted: move |event| async move { let _ = event.set_focus(true).await; },
                    "{page.title}"
                }
                if busy { span { role: "status", "处理中…" } }
                button {
                    class: "quiet",
                    onclick: move |_| { client.dispatch(Action::ToolClose { generation }); },
                    "关闭"
                }
            }
            if !page.error.is_empty() {
                div { class: "notice", role: "alert", "{page.error}" }
            }
            div { class: "scroll",
                div { class: "tool-rows",
                    for (index, row) in page.rows.iter().enumerate() {
                        {tool_row(client, row, generation, index as i32, busy)}
                    }
                }
            }
        }
    }
}

fn tool_row(mut client: Client, row: &ToolRow, generation: i32, index: i32, busy: bool) -> Element {
    match row.kind {
        ToolKind::Field | ToolKind::Secret => rsx! {
            label { class: "tool-field",
                "{row.label}"
                input {
                    r#type: if row.kind == ToolKind::Secret { "password" } else { "text" },
                    initial_value: "{row.detail}", autocomplete: "off", spellcheck: "false",
                    readonly: busy,
                    // 编辑值由原生输入框和共享层持有，不发布到界面快照。
                    oninput: move |event| {
                        client.chat.write().dispatch(Action::ToolInput {
                            generation, index, text: event.value(),
                        });
                    },
                }
            }
        },
        ToolKind::Text => rsx! {
            label { class: "tool-field",
                "{row.label}"
                textarea {
                    rows: "5",
                    initial_value: "{row.detail}", autocomplete: "off", spellcheck: "false",
                    readonly: busy,
                    oninput: move |event| {
                        client.chat.write().dispatch(Action::ToolInput {
                            generation, index, text: event.value(),
                        });
                    },
                }
            }
        },
        ToolKind::Canvas if client.state.read().tools.zoomable => rsx! {
            img {
                alt: "{row.label}", src: "{row.detail}", draggable: "false",
                "data-picture-generation": "{generation}",
            }
        },
        ToolKind::Canvas => rsx! {
            Drawing { key:"{generation}",generation,source:row.detail.clone(),label:row.label.clone() }
        },
        ToolKind::Image => rsx! {
            img { alt: "{row.label}", src: "{row.detail}", max_width: "100%" }
        },
        ToolKind::Note => rsx! {
            div { class: "tool-note",
                strong { "{row.label}" }
                if !row.detail.is_empty() { small { "{row.detail}" } }
            }
        },
        ToolKind::Button | ToolKind::Danger => rsx! {
            button {
                class: if row.kind == ToolKind::Danger { "danger" } else { "quiet" },
                disabled: busy,
                "data-editor-key": row.shortcut.map(|key| key.to_string()),
                onclick: move |_| { client.dispatch(Action::ToolClick { generation, index }); },
                strong { "{row.label}" }
                if !row.detail.is_empty() { small { "{row.detail}" } }
            }
        },
    }
}

#[component]
fn Drawing(generation: i32, source: String, label: String) -> Element {
    let client: Client = use_context();
    let mut points = use_signal(Vec::<[f32; 2]>::new);
    let sketch = client.state.read().tools.sketch;
    let mut overlay = use_signal(String::new);
    let sample = |event: &MouseEvent| {
        let p = event.element_coordinates();
        [p.x as f32, p.y as f32]
    };
    let finish = move |event: MouseEvent| {
        overlay.set(String::new());
        let mut stroke = std::mem::take(&mut *points.write());
        if !stroke.is_empty() {
            stroke.push(sample(&event));
            client.dispatch(Action::ToolStroke {
                generation,
                points: stroke,
            });
        }
    };
    rsx! {
        div { position:"relative", align_self:"start", justify_self:"start",
        img { alt: "{label}", src:"{source}", draggable:"false", cursor:"crosshair", display:"block",
            onmousedown:move |event| {
                event.prevent_default();
                points.set(vec![sample(&event)]);
            },
            onmousemove:move |event| {
                let len=points.peek().len();
                if (1..8191).contains(&len) && let Some(brush) = sketch {
                    points.write().push(sample(&event));
                    overlay.set(brush.uri(&points.peek()));
                }
            },
            onmouseup:finish,
            onmouseleave:finish,
        }
        if !overlay.read().is_empty() {
            img { alt: "", src:"{overlay}", position:"absolute", left:"0", top:"0", pointer_events:"none" }
        }
        }
    }
}
