use crate::{
    Error, RpcResult, State, now,
    session::{Login, Peer, Status},
};
use axum::extract::ws::Utf8Bytes;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

fn room() -> (State, mpsc::Receiver<Utf8Bytes>) {
    let db = crate::storage::test_database();
    db.execute_batch(
        "BEGIN;
        INSERT INTO users(username,password_hash) VALUES('a',printf('%060d',1)),('b',printf('%060d',2));
        INSERT INTO login_sessions(user_id,token_hash,installation,device_name,client_type,created_at,last_seen)
            SELECT id,printf('%064d',id),'','test','test',unixepoch()*1000,unixepoch()*1000 FROM users;
        INSERT INTO conversations(kind,title,owner_id,activity) VALUES('group','test',1,1);
        INSERT INTO conversation_members(conversation_id,user_id) VALUES(1,1),(1,2);
        COMMIT;",
    )
    .unwrap();
    let mut state = State::new(db);
    let (events, inbox) = mpsc::channel(64);
    for id in 1..=2 {
        let login = Login {
            user: id,
            id,
            expires: now() + 300_000,
            username: if id == 1 { "a" } else { "b" }.to_owned(),
            device: String::new(),
            seen: Default::default(),
        };
        let peer = Peer {
            login,
            events: events.clone(),
            close: watch::channel(Status::Connected).0,
        };
        state.peers.insert(id as u64, peer);
    }
    (state, inbox)
}

fn next(inbox: &mut mpsc::Receiver<Utf8Bytes>) -> Value {
    serde_json::from_str(&inbox.try_recv().unwrap()).unwrap()
}

fn call(state: &mut State, client: u64, method: &str, params: Value) -> RpcResult {
    crate::session::call(state, client, method, &params)
}

#[test]
fn clear_hides_quotes_and_content_even_after_retries() {
    let (mut state, mut inbox) = room();
    let text = json!({"conversation":1,"text":"private","client_id":17});
    let original = call(&mut state, 1, "send_message", text.clone()).unwrap();
    assert_eq!(next(&mut inbox)["params"]["client_id"], Value::Null);
    state
        .db
        .execute(
            "UPDATE conversation_members SET cleared_message_id=1 WHERE user_id=2",
            [],
        )
        .unwrap();
    let reply = call(
        &mut state,
        1,
        "send_message",
        json!({"conversation":1,"text":"visible","client_id":18,"reply_to":1}),
    )
    .unwrap();
    assert_eq!(reply["reply"]["text"], "private");
    assert_eq!(next(&mut inbox)["params"]["reply"], Value::Null);
    let page = call(&mut state, 2, "get_messages", json!({"conversation":1})).unwrap();
    assert_eq!(page["messages"].as_array().unwrap().len(), 1);
    assert_eq!(page["messages"][0]["reply"], Value::Null);
    let forward = call(
        &mut state,
        2,
        "send_message",
        json!({"conversation":1,"forward":1,"client_id":19}),
    );
    assert!(matches!(forward, Err(Error::Rpc(-32006, _))));
    assert_eq!(
        original,
        call(&mut state, 1, "send_message", text.clone()).unwrap()
    );
    state
        .db
        .execute(
            "UPDATE conversation_members SET cleared_message_id=1 WHERE user_id=1",
            [],
        )
        .unwrap();
    let retry = call(&mut state, 1, "send_message", text).unwrap();
    assert_eq!(
        retry,
        json!({"id":1,"conversation":1,"client_id":17,"from":1,"hidden":true})
    );
    assert!(inbox.try_recv().is_err());
}

#[test]
fn invalid_bundle_rolls_back_and_allows_client_id_reuse() {
    let (mut state, _inbox) = room();
    call(
        &mut state,
        1,
        "send_message",
        json!({"conversation":1,"text":"original","client_id":1}),
    )
    .unwrap();
    let failed = call(
        &mut state,
        1,
        "send_message",
        json!({"conversation":1,"bundle":[1,99],"client_id":2}),
    );
    assert!(matches!(failed, Err(Error::Rpc(-32006, _))));
    let saved = call(
        &mut state,
        1,
        "send_message",
        json!({"conversation":1,"text":"retry","client_id":2}),
    )
    .unwrap();
    let bundle = call(
        &mut state,
        1,
        "send_message",
        json!({"conversation":1,"bundle":[saved["id"],1],"client_id":3}),
    )
    .unwrap();
    let hits = call(
        &mut state,
        1,
        "search_all_messages",
        json!({"query":"条聊天记录"}),
    )
    .unwrap();
    assert_eq!(hits["messages"][0]["id"], bundle["id"]);
    call(
        &mut state,
        1,
        "delete_message",
        json!({"conversation":1,"message":1}),
    )
    .unwrap();
    let page = call(
        &mut state,
        2,
        "get_forwarded_messages",
        json!({"conversation":1,"message":bundle["id"]}),
    )
    .unwrap();
    assert_eq!(page["items"][0]["body"], "original");
    assert_eq!(page["items"][1]["body"], "retry");
}

#[test]
fn quiz_projects_each_viewers_vote_and_hides_answer_until_close() {
    let (mut state, mut inbox) = room();
    let poll = json!({"conversation":1,"text":"which","client_id":5,"poll_options":["a","b"],
        "poll_settings":{"multiple":false,"anonymous":true,"correct":1,"explanation":"answer"}});
    call(&mut state, 1, "send_message", poll).unwrap();
    assert_eq!(next(&mut inbox)["params"]["poll"]["correct"], 0);
    let vote = json!({"conversation":1,"message":1,"choices":2});
    let result = call(&mut state, 2, "vote_poll", vote.clone()).unwrap();
    assert_eq!(result["summary"]["correct"], 1);
    assert_eq!(result["summary"]["selection"], 2);
    let event = next(&mut inbox);
    assert_eq!(event["params"]["summary"]["selection"], 0);
    assert_eq!(event["params"]["summary"]["correct"], 0);
    assert_eq!(event["params"]["summary"]["options"][1]["votes"], 0);
    assert_eq!(result, call(&mut state, 2, "vote_poll", vote).unwrap());
    assert!(inbox.try_recv().is_err());
    let closed = call(
        &mut state,
        1,
        "close_poll",
        json!({"conversation":1,"message":1}),
    )
    .unwrap();
    assert_eq!(closed["summary"]["options"][1]["votes"], 1);
    assert_eq!(closed["summary"]["explanation"], "answer");
    assert_eq!(closed["summary"]["recent"], json!([]));
}

#[test]
fn one_frame_is_shared_unless_the_quote_is_hidden() {
    let (mut state, mut inbox) = room();
    state
        .db
        .execute_batch(
            "INSERT INTO users(username,password_hash) VALUES('c',printf('%060d',3)),('d',printf('%060d',4));
            INSERT INTO conversation_members(conversation_id,user_id) VALUES(1,3),(1,4);",
        )
        .unwrap();
    let (events, mut others) = mpsc::channel(8);
    for id in 3..=4 {
        let login = Login {
            user: id,
            id,
            expires: now() + 300_000,
            username: String::new(),
            device: String::new(),
            seen: Default::default(),
        };
        let peer = Peer {
            login,
            events: events.clone(),
            close: watch::channel(Status::Connected).0,
        };
        state.peers.insert(id as u64, peer);
    }
    let send = |id, reply: Option<i64>| json!({"conversation":1,"text":"x","client_id":id,"reply_to":reply});
    call(&mut state, 1, "send_message", send(1, None)).unwrap();
    let full = inbox.try_recv().unwrap();
    for _ in 3..=4 {
        assert_eq!(others.try_recv().unwrap().as_ptr(), full.as_ptr());
    }
    state
        .db
        .execute(
            "UPDATE conversation_members SET cleared_message_id=1 WHERE user_id>2",
            [],
        )
        .unwrap();
    call(&mut state, 1, "send_message", send(2, Some(1))).unwrap();
    let mut full = next(&mut inbox);
    let hidden = others.try_recv().unwrap();
    assert_eq!(others.try_recv().unwrap().as_ptr(), hidden.as_ptr());
    assert_eq!(full["params"]["reply"]["id"], 1);
    full["params"]["reply"] = Value::Null;
    assert_eq!(serde_json::from_str::<Value>(&hidden).unwrap(), full);
}

#[test]
fn history_page_matches_each_message_read_alone() {
    let (mut state, _inbox) = room();
    let send = |state: &mut State, id: i64, extra: Value| {
        let mut params = json!({"conversation":1,"client_id":id});
        params
            .as_object_mut()
            .unwrap()
            .append(&mut extra.as_object().unwrap().clone());
        call(state, 1 + id as u64 % 2, "send_message", params).unwrap();
    };
    let poll = json!({"text":"问","poll_options":["a","b"]});
    send(
        &mut state,
        1,
        json!({"text":"@a @b 你好","mention_all":false}),
    );
    send(&mut state, 2, json!({"text":"回复","reply_to":1}));
    send(&mut state, 3, poll);
    send(&mut state, 4, json!({"forward":1}));
    send(&mut state, 5, json!({"text":"@a","markdown":true}));
    send(&mut state, 6, json!({"bundle":[1, 2]}));
    send(&mut state, 7, json!({"text":"删除","reply_to":5}));
    for (client, id, emoji) in [(2, 5, "🎉"), (1, 5, "👍"), (1, 2, "👍"), (2, 2, "👍")] {
        let reaction = json!({"conversation":1,"message":id,"emoji":emoji});
        call(&mut state, client, "set_message_reaction", reaction).unwrap();
    }
    let gone = json!({"conversation":1,"message":7});
    call(&mut state, 2, "delete_message", gone).unwrap();
    for user in 1..=2 {
        let page = call(&mut state, user, "get_messages", json!({"conversation":1})).unwrap();
        let messages = page["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 7);
        for (index, message) in messages.iter().enumerate() {
            let alone = super::message(&state.db, user as i64, index as i64 + 1).unwrap();
            assert_eq!(*message, alone);
        }
        assert_eq!(messages[0]["mentions"].as_array().unwrap().len(), 2);
        assert_eq!(
            messages[1]["reactions"],
            json!([{"emoji":"👍","users":[1,2]}])
        );
        assert_eq!(
            messages[4]["reactions"][0],
            json!({"emoji":"🎉","users":[2]})
        );
        assert_eq!(messages[4]["mentions"], json!([{"user":1,"username":"a"}]));
        assert_eq!(messages[2]["poll"]["participants"], 0);
        assert_eq!(messages[6]["deleted"], true);
    }
}

#[test]
fn changes_since_a_revision_match_the_events_and_too_many_reset_the_page() {
    let (mut state, mut inbox) = room();
    let since = |state: &mut State, since: i64| {
        let params = json!({"conversation":1,"since":since});
        call(state, 2, "get_messages", params).unwrap()
    };
    let ids = |page: &Value| {
        let messages = page["messages"].as_array().unwrap();
        messages
            .iter()
            .map(|m| m["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    let send = |state: &mut State, id: i64| {
        let params = json!({"conversation":1,"text":"内容","client_id":id});
        call(state, 1, "send_message", params).unwrap()
    };
    for id in 1..=4 {
        assert_eq!(
            send(&mut state, id)["revision"],
            next(&mut inbox)["params"]["revision"]
        );
    }
    let first = since(&mut state, 0);
    assert_eq!(first["reset"], true);
    assert_eq!(ids(&first), [1, 2, 3, 4]);
    let cursor = first["revision"].as_i64().unwrap();
    assert_eq!(ids(&since(&mut state, cursor)), [0i64; 0]);
    for (method, params) in [
        ("delete_message", json!({"conversation":1,"message":3})),
        (
            "edit_message",
            json!({"conversation":1,"message":1,"text":"改"}),
        ),
        (
            "set_message_reaction",
            json!({"conversation":1,"message":2,"emoji":"👍"}),
        ),
    ] {
        let reply = call(&mut state, 1, method, params.clone()).unwrap();
        let event = next(&mut inbox);
        assert_eq!(reply["revision"], event["params"]["revision"]);
        let page = since(&mut state, reply["revision"].as_i64().unwrap() - 1);
        assert_eq!(ids(&page), [params["message"].as_i64().unwrap()]);
        assert_eq!(page["messages"][0]["revision"], reply["revision"]);
    }
    let page = since(&mut state, cursor);
    assert_eq!(page["reset"], false);
    assert_eq!(ids(&page), [1, 2, 3]);
    assert_eq!(page["messages"][2]["deleted"], true);

    for id in 5..=101 {
        send(&mut state, id);
        next(&mut inbox);
    }
    let full = since(&mut state, cursor);
    assert_eq!((full["reset"] == false, ids(&full).len()), (true, 100));
    send(&mut state, 102);
    for old in [0, cursor, i64::MAX] {
        let page = since(&mut state, old);
        assert_eq!(page["reset"], true);
        assert_eq!(page["has_more"], true);
        assert_eq!(ids(&page), (53..=102).collect::<Vec<_>>());
    }
    let mut recent = state.db.prepare(super::history::CHANGES).unwrap();
    assert!(
        recent
            .exists([1, full["revision"].as_i64().unwrap(), 0, 101])
            .unwrap()
    );
    let steps = recent.get_status(rusqlite::StatementStatus::VmStep);
    assert!(steps < 50, "更早的变化也被读取：{steps}");
    drop(recent);
    for extra in [
        json!({"since":-1}),
        json!({"since":1,"before":2}),
        json!({"since":1,"after":2}),
        json!({"since":1,"around":2}),
        json!({"since":1,"category":"all"}),
    ] {
        let mut params = json!({"conversation":1});
        params
            .as_object_mut()
            .unwrap()
            .append(&mut extra.as_object().unwrap().clone());
        assert_eq!(
            call(&mut state, 2, "get_messages", params),
            Err(Error::Invalid)
        );
    }
}

#[test]
fn poll_changes_carry_the_revision_of_the_message() {
    let (mut state, mut inbox) = room();
    let poll = json!({"conversation":1,"text":"问","client_id":1,"poll_options":["a","b"]});
    call(&mut state, 1, "send_message", poll).unwrap();
    next(&mut inbox);
    let vote = json!({"conversation":1,"message":1,"choices":1});
    let reply = call(&mut state, 2, "vote_poll", vote).unwrap();
    assert_eq!(next(&mut inbox)["params"]["revision"], reply["revision"]);
    let page = call(&mut state, 1, "get_messages", json!({"conversation":1})).unwrap();
    assert_eq!(page["messages"][0]["revision"], reply["revision"]);
}

mod properties;
