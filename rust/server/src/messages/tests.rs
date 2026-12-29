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

mod properties;
