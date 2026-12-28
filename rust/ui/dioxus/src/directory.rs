use crate::{Client, TextForm};
use chat_ui_core::Action;
use dioxus::prelude::*;

#[component]
pub fn Directory() -> Element {
    let mut client: Client = use_context();
    let state = client.state.read();
    rsx! {
        section {
            header { class: "bar",
                h2 { class: "grow", "公开频道" }
                button { class: "quiet", onclick: move |_| client.directory.set(false), "返回聊天" }
            }
            TextForm {
                class: "bar tools", label: "搜索", placeholder: "搜索频道名称",
                submit: move |query| {
                    client.dispatch(Action::Discover { query });
                    false
                },
            }
            div { class: "scroll",
                if state.channels.is_empty() {
                    div { class: "empty", "暂无公开频道" }
                }
                for channel in &state.channels {
                    {
                        let id = channel.id;
                        rsx! {
                            div { class: "bar channel", key: "{id}",
                                div { class: "grow",
                                    strong { "{channel.title}" }
                                    small { "{channel.detail}" }
                                }
                                if channel.subscribed {
                                    button { class: "quiet", onclick: move |_| client.open(id), "打开" }
                                } else {
                                    button { onclick: move |_| { client.dispatch(Action::Subscribe { id }); }, "订阅" }
                                }
                            }
                        }
                    }
                }
                if state.more_channels {
                    button {
                        class: "quiet center", onclick: move |_| { client.dispatch(Action::MoreChannels); },
                        "加载更多频道"
                    }
                }
            }
            details { class: "create",
                summary { "创建频道" }
                TextForm {
                    class: "bar", label: "创建", placeholder: "新频道名称",
                    submit: move |title| client.dispatch(Action::Create { title }),
                }
            }
        }
    }
}
