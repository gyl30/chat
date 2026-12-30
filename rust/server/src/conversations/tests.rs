use super::*;
use crate::session::{Login, Peer, State, Status};
use rusqlite::params;
use tokio::sync::{mpsc, watch};

fn with_group(check: impl FnOnce(&mut State, i64)) {
    let db = crate::storage::test_database();
    let mut state = State::new(db);
    let mut inboxes = Vec::new();
    for user in 1..=3 {
        let username = format!("user{user}");
        state
            .db
            .execute(
                "INSERT INTO users(id,username,password_hash) VALUES(?,?,hex(zeroblob(30)))",
                params![user, username],
            )
            .unwrap();
        state.db.execute(
            "INSERT INTO login_sessions(id,user_id,token_hash,installation,device_name,client_type,created_at,last_seen)
             VALUES(?1,?1,hex(randomblob(32)),'','test','test',?2,?2)",[user,now()]).unwrap();
        let (events, inbox) = mpsc::channel(32);
        inboxes.push(inbox);
        state.peers.insert(
            user as u64,
            Peer {
                login: Login {
                    user,
                    id: user,
                    expires: now() + 60000,
                    username,
                    device: String::new(),
                    seen: Default::default(),
                },
                events,
                close: watch::channel(Status::Connected).0,
            },
        );
    }
    state.db.execute_batch("INSERT INTO contacts(owner_id,contact_id,created_at) VALUES(1,2,0),(2,1,0),(1,3,0),(3,1,0)").unwrap();
    let group = call(
        &mut state,
        1,
        "create_group",
        json!({"members":[2,3],"title":"讨论组"}),
    )
    .unwrap();
    check(&mut state, group["conversation"].as_i64().unwrap());
}

fn call(state: &mut State, actor: u64, method: &str, params: Value) -> RpcResult {
    crate::session::call(state, actor, method, &params)
}

#[test]
fn only_the_successor_can_dissolve_after_a_transfer() {
    with_group(|s, g| {
        let target = json!({"conversation":g,"user":2});
        let group = json!({"conversation":g});
        assert!(matches!(
            call(s, 1, "transfer_group_owner", target.clone()),
            Err(Error::Rpc(-32009, _))
        ));
        call(
            s,
            1,
            "set_group_admin",
            json!({"conversation":g,"user":2,"admin":true}),
        )
        .unwrap();
        call(s, 1, "transfer_group_owner", target).unwrap();
        let members = call(s, 3, "get_members", group.clone()).unwrap();
        assert_eq!(members["members"][0]["role"], "admin");
        assert_eq!(members["members"][1]["role"], "owner");
        assert!(matches!(
            call(s, 1, "dissolve_group", group.clone()),
            Err(Error::Rpc(-32009, _))
        ));
        assert_eq!(
            call(s, 2, "dissolve_group", group.clone()).unwrap(),
            json!({"changed":true})
        );
        assert_eq!(
            call(s, 2, "dissolve_group", group).unwrap(),
            json!({"changed":false})
        );
    })
}

#[test]
fn sync_returns_only_what_changed_for_the_user() {
    with_group(|s, g| {
        let sync = |s: &mut State, user, since| call(s, user, "sync", json!({"since":since}));
        let first = sync(s, 3, 0).unwrap();
        assert_eq!(first["conversations"][0]["id"], g);
        assert_eq!(first["reset"], false);
        let cursor = first["revision"].as_i64().unwrap();
        let idle = sync(s, 3, cursor).unwrap();
        assert_eq!(idle["conversations"], json!([]));
        call(s, 3, "leave_group", json!({"conversation":g})).unwrap();
        let left = sync(s, 3, cursor).unwrap();
        assert_eq!(left["removed"], json!([g]));
        let others = sync(s, 1, cursor).unwrap();
        assert_eq!(others["conversations"][0]["member_count"], 2);
        assert_eq!(sync(s, 1, i64::MAX).unwrap()["reset"], true);
        for params in [
            json!({}),
            json!({"since":-1}),
            json!({"since":0,"before":1}),
        ] {
            assert_eq!(call(s, 1, "sync", params), Err(Error::Invalid));
        }
    });
}

#[test]
fn rejoining_keeps_mute_but_discards_old_history_and_drafts() {
    with_group(|s, g| {
        let group = json!({"conversation":g});
        call(
            s,
            1,
            "set_group_member_mute",
            json!({"conversation":g,"user":3,"seconds":-1}),
        )
        .unwrap();
        call(
            s,
            3,
            "set_draft",
            json!({"conversation":g,"text":"旧草稿","edited":1}),
        )
        .unwrap();
        call(s, 3, "leave_group", group.clone()).unwrap();
        s.db.execute("INSERT INTO messages(conversation_id,sender_id,body,created_at) VALUES(?,1,'入群之前',1)",[g]).unwrap();
        let message = s.db.last_insert_rowid();
        call(
            s,
            1,
            "invite_group_members",
            json!({"conversation":g,"members":[3]}),
        )
        .unwrap();
        let members = call(s, 3, "get_members", group).unwrap();
        assert_eq!(members["members"][2]["joined_message_id"], message);
        assert_eq!(
            call(s, 3, "get_drafts", json!({})).unwrap(),
            json!({"drafts":[]})
        );
        assert!(matches!(
            call(
                s,
                3,
                "mark_read",
                json!({"conversation":g,"message":message})
            ),
            Err(Error::Invalid)
        ));
        let typing = json!({"conversation":g,"typing":true});
        assert!(matches!(
            call(s, 3, "set_typing", typing.clone()),
            Err(Error::Rpc(-32006, _))
        ));
        call(
            s,
            1,
            "set_group_member_mute",
            json!({"conversation":g,"user":3,"seconds":0}),
        )
        .unwrap();
        assert_eq!(
            call(s, 3, "set_typing", typing).unwrap(),
            json!({"realtime":true})
        );
    })
}

#[test]
fn subscriptions_grant_history_but_never_group_or_publication_rights() {
    with_group(|state, group| {
        let channel = call(state, 1, "create_channel", json!({"title": "更新"})).unwrap();
        let id = channel["conversation"].as_i64().unwrap();
        let post = json!({"conversation":id, "text":"第一期", "client_id":1});
        call(state, 1, "send_message", post.clone()).unwrap();
        assert!(matches!(
            call(state, 2, "subscribe_channel", json!({"conversation":group})),
            Err(Error::Rpc(-32006, _))
        ));
        for changed in [true, false] {
            assert_eq!(
                call(state, 2, "subscribe_channel", channel.clone()).unwrap(),
                json!({"changed":changed})
            );
        }
        let history = call(state, 2, "get_messages", channel.clone()).unwrap();
        assert_eq!(history["messages"][0]["text"], "第一期");
        assert!(
            call(
                state,
                1,
                "set_group_admin",
                json!({"conversation":id,"user":2,"admin":true})
            )
            .is_err()
        );
        assert!(matches!(
            call(state, 2, "send_message", post),
            Err(Error::Rpc(-32006, _))
        ));
        assert!(matches!(
            call(state, 2, "delete_channel", channel.clone()),
            Err(Error::Rpc(-32009, _))
        ));
        call(state, 2, "unsubscribe_channel", channel.clone()).unwrap();
        assert!(matches!(
            call(state, 2, "get_messages", channel),
            Err(Error::Rpc(-32006, _))
        ));
    });
}
