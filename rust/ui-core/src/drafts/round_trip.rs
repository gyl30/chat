use super::*;
use crate::Action;
use serde_json::{Value, json};

use crate::test_support::{account, wait};

fn call(chat: &mut Chat, method: &'static str, params: Value) -> Value {
    let (tx, rx) = tokio::sync::oneshot::channel();
    assert!(chat.submit(Command::Request(method, params, tx)));
    rx.blocking_recv().unwrap().unwrap()
}

#[test]
#[ignore = "需要 CHAT_TEST_URL 指向隔离聊天服务"]
fn synced_options_reach_the_other_account_only_after_confirmation() {
    let mut owner = account("draftowner");
    let mut peer = account("draftpeer");
    call(
        &mut owner,
        "send_friend_request",
        json!({"user":peer.state.user}),
    );
    call(
        &mut peer,
        "respond_friend_request",
        json!({"user":owner.state.user,"accept":true}),
    );
    let room = call(
        &mut owner,
        "create_group",
        json!({"title":"同步草稿","members":[peer.state.user]}),
    )["conversation"]
        .as_i64()
        .unwrap();
    let original = call(
        &mut peer,
        "send_message",
        json!({"conversation":room,"client_id":1,"text":"原文"}),
    )["id"]
        .as_i64()
        .unwrap();
    assert!(owner.dispatch(Action::Refresh));
    wait(&mut owner, |s| s.rooms.iter().any(|r| r.id == room));
    assert!(owner.dispatch(Action::Open { id: room }));
    wait(&mut owner, |s| s.writable && s.messages.len() == 1);
    let body = "**请查看**";
    call(
        &mut owner,
        "set_draft",
        json!({"conversation":room, "text":body, "reply_to":original,
            "markdown":true,"mention_all":true,"edited":chrono::Utc::now().timestamp_millis()}),
    );
    wait(&mut owner, |s| s.draft == body);
    assert!(owner.dispatch(Action::Send { text: body.into() }));
    let page = &owner.state.tools;
    assert_eq!(page.title, "确认发送草稿");
    assert!(page.rows.iter().any(|r| r.detail.contains("原文")));
    assert!(page.rows.iter().any(|r| r.label.contains("Markdown")));
    let index = page
        .rows
        .iter()
        .position(|r| r.label == "确认发送并提醒所有人")
        .unwrap();
    assert_eq!(
        call(&mut peer, "get_messages", json!({"conversation":room}))["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(owner.dispatch(Action::ToolClick {
        generation: page.generation,
        index: index as i32
    }));
    wait(&mut owner, |s| s.messages.len() == 2 && s.draft.is_empty());
    let messages = call(&mut peer, "get_messages", json!({"conversation":room}));
    let sent = &messages["messages"][1];
    assert_eq!(sent["text"], body);
    assert_eq!(sent["reply"]["id"], original);
    assert_eq!(sent["markdown"], true);
    assert_eq!(sent["mention_all"], true);
}
