use super::*;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn lost_send_delete_and_read_responses_do_not_duplicate_events(
        retries in prop::collection::vec((1..=8i64, any::<bool>()), 1..32)
    ) {
        let (mut state, mut inbox) = room();
        let send = |id| json!({"conversation":1,"text":format!("消息{id}"),"client_id":id});
        for id in 1..=8 {
            let message = call(&mut state, 1, "send_message", send(id)).unwrap();
            prop_assert_eq!(message["id"].as_i64(), Some(id));
            prop_assert_eq!(&inbox.try_recv().unwrap()["method"], "message");
        }
        let read = crate::session::route("mark_read").unwrap();
        let mut through = 0;
        let mut deleted = std::collections::HashSet::new();
        for (id, delete) in retries {
            let params = json!({"conversation":1,"message":id});
            let event = if delete {
                call(&mut state, 1, "delete_message", params).unwrap();
                deleted.insert(id).then_some("message_updated")
            } else {
                let result = state
                    .transaction(2, |ctx| read(ctx, "mark_read", &params))
                    .unwrap();
                let advanced = id > through;
                through = through.max(id);
                prop_assert_eq!(result["message"].as_i64(), Some(through));
                advanced.then_some("read")
            };
            let retry = call(&mut state, 1, "send_message", send(id)).unwrap();
            prop_assert_eq!(retry["id"].as_i64(), Some(id));
            prop_assert_eq!(retry["deleted"] == true, deleted.contains(&id));
            if let Some(method) = event {
                prop_assert_eq!(&inbox.try_recv().unwrap()["method"], method);
            }
            prop_assert!(inbox.try_recv().is_err());
        }
    }

    #[test]
    fn search_never_opens_invisible_archives(
        distance in prop_oneof![1..512i64, 512..1024i64], scoped in any::<bool>()
    ) {
        let (mut state, _inbox) = room();
        let db = &state.db;
        db.execute_batch(
            "INSERT INTO archives(month,state,updated_at) VALUES('2026-01','complete',1);
                 INSERT INTO messages(id,conversation_id,sender_id,archive_key,created_at)
                 SELECT 1,1,2,object_key,1 FROM archives;
                 UPDATE conversation_members SET cleared_message_id=1 WHERE user_id=1;",
        )
        .unwrap();
        db.execute(
            "INSERT INTO messages(id,conversation_id,sender_id,body,created_at) VALUES(?,1,2,'可见',2)",
            [distance + 1],
        )
        .unwrap();
        let mut params = json!({"query":"可见"});
        if scoped {
            params["conversation"] = json!(1);
        }
        let result = call(&mut state, 1, "search_all_messages", params.clone()).unwrap();
        prop_assert_eq!(result["messages"].as_array().unwrap().len(), 1);
        prop_assert_eq!(result["messages"][0]["id"].as_i64(), Some(distance + 1));
        // 对仍可见的用户，缺失归档应报错，避免把缺失数据解释成空结果。
        prop_assert!(call(&mut state, 2, "search_all_messages", params).is_err());
    }

    #[test]
    fn descending_search_matches_visible_rows_across_pages(
        step in 1..21i64, joined in 0..25i64, cleared in 0..25i64,
        scope in any::<bool>(), high in any::<bool>(),
        kinds in prop::collection::vec(0..10u8, 60..151)
    ) {
        let (mut state, _inbox) = room();
        let tx = state.db.transaction().unwrap();
        let end = if high { i64::MAX } else { 10000 };
        let base = end - (kinds.len() as i64 - 1) * step;
        tx.execute_batch(
            "INSERT INTO conversations(kind,title,owner_id,activity) VALUES('group','其他',2,2);
                    INSERT INTO conversation_members(conversation_id,user_id) VALUES(2,2)",
        )
        .unwrap();
        tx.execute(
            "UPDATE conversation_members SET joined_message_id=?,cleared_message_id=? WHERE user_id=1",
            [base + step * joined, base + step * cleared],
        )
        .unwrap();
        let mut expected = Vec::new();
        for (i, kind) in kinds.iter().copied().enumerate() {
            let id = base + i as i64 * step;
            let room = if kind == 0 { 2 } else { 1 };
            let body = match kind {
                1 => "",
                2 | 3 => "其他",
                _ => "NeEdLe",
            };
            let caption = (kind == 3).then_some("needle");
            tx.execute("INSERT INTO messages(id,conversation_id,sender_id,body,caption,deleted,created_at) VALUES(?,?,2,?,?,?,1)",
                        rusqlite::params![id,room,body,caption,kind==1]).unwrap();
            if i as i64 > joined.max(cleared) && kind >= 3 {
                expected.push(id);
            }
        }
        tx.commit().unwrap();
        expected.reverse();
        let mut request = json!({"query":"needle"});
        if scope {
            request["conversation"] = json!(1);
        }
        for page in 0..3 {
            let result = call(&mut state, 1, "search_all_messages", request.clone()).unwrap();
            let ids = result["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["id"].as_i64().unwrap())
                .collect::<Vec<_>>();
            let remaining = &expected[page * 50..];
            prop_assert_eq!(&ids[..], &remaining[..remaining.len().min(50)]);
            let cursor = (remaining.len() > 50).then(|| remaining[49]);
            prop_assert_eq!(result["next_before"].as_i64(), cursor);
            let Some(next) = cursor else { break };
            request["before"] = json!(next);
        }
    }

    #[test]
    fn first_page_includes_highest_id_but_before_is_exclusive(
        id in prop_oneof![Just(i64::MAX), 1..i64::MAX]
    ) {
        let (mut state, _inbox) = room();
        state.db.execute("INSERT INTO messages(id,conversation_id,sender_id,body,created_at) VALUES(?,1,2,'x',1)",[id]).unwrap();
        state
            .db
            .execute("INSERT INTO message_bookmarks VALUES(?,1,?,1)", [id, id])
            .unwrap();
        state
            .db
            .execute(
                "INSERT INTO users(id,username,password_hash) VALUES(?,'c',printf('%060d',3))",
                [id.max(3)],
            )
            .unwrap();
        state
            .db
            .execute("INSERT INTO group_join_requests VALUES(1,?,1)", [id.max(3)])
            .unwrap();
        for (method, key, mut params) in [
            ("get_messages", "messages", json!({"conversation":1})),
            ("search_all_messages", "messages", json!({"query":"x"})),
            ("list_message_bookmarks", "bookmarks", json!({})),
            (
                "get_group_join_requests",
                "requests",
                json!({"conversation":1}),
            ),
        ] {
            let handler = crate::session::route(method).unwrap();
            for count in [1, 0] {
                let result = state
                    .transaction(1, |ctx| handler(ctx, method, &params))
                    .unwrap();
                prop_assert_eq!(
                    result[key].as_array().unwrap().len(),
                    count,
                    "{} {:?}",
                    method,
                    params
                );
                params["before"] = json!(if key == "requests" { id.max(3) } else { id });
            }
        }
    }

    #[test]
    fn notifications_preserve_device_order_and_commit_boundary(
        events in prop::collection::vec((1..4i64, any::<bool>()), 0..16),
        revoke in any::<bool>(), commit in any::<bool>()
    ) {
        let (mut state, mut original) = room();
        let (tx, mut other) = mpsc::channel(32);
        state.peers.insert(
            3,
            Peer {
                login: Login {
                    user: 1,
                    id: 3,
                    expires: now() + 300_000,
                    username: "a".into(),
                    device: "other".into(),
                },
                events: tx,
                close: watch::channel(Status::Connected).0,
            },
        );
        let result = state.transaction(1, |ctx| {
            for (index, &(user, all)) in events.iter().enumerate() {
                let params = json!({"index":index});
                if all {
                    ctx.notify_all(user, "event", params);
                } else {
                    ctx.notify(user, "event", params);
                }
            }
            if revoke {
                ctx.revoked.push(3);
            }
            if commit { Ok(()) } else { Err(Error::Invalid) }
        });
        prop_assert_eq!(result.is_ok(), commit);
        let mut want = Vec::new();
        let mut want_other = Vec::new();
        for (i, &(user, all)) in events.iter().enumerate() {
            if commit && (user == 2 || (user == 1 && all)) {
                want.push(i as u64);
            }
            if commit && !revoke && user == 1 {
                want_other.push(i as u64);
            }
        }
        let received = |rx: &mut mpsc::Receiver<Value>| {
            std::iter::from_fn(|| rx.try_recv().ok())
                .map(|v| v["params"]["index"].as_u64().unwrap())
                .collect::<Vec<_>>()
        };
        prop_assert_eq!(received(&mut original), want);
        prop_assert_eq!(received(&mut other), want_other);
    }
}
