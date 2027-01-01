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
            prop_assert_eq!(&next(&mut inbox)["method"], "message");
        }
        let mut through = 0;
        let mut deleted = std::collections::HashSet::new();
        for (id, delete) in retries {
            let params = json!({"conversation":1,"message":id});
            let event = if delete {
                call(&mut state, 1, "delete_message", params).unwrap();
                deleted.insert(id).then_some("message_updated")
            } else {
                let result = call(&mut state, 2, "mark_read", params).unwrap();
                let advanced = id > through;
                through = through.max(id);
                prop_assert_eq!(result["message"].as_i64(), Some(through));
                advanced.then_some("read")
            };
            let retry = call(&mut state, 1, "send_message", send(id)).unwrap();
            prop_assert_eq!(retry["id"].as_i64(), Some(id));
            prop_assert_eq!(retry["deleted"] == true, deleted.contains(&id));
            if let Some(method) = event {
                prop_assert_eq!(&next(&mut inbox)["method"], method);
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
                 INSERT INTO messages(id,conversation_id,sender_id,body,created_at) VALUES(1,1,2,'可见',1);
                 UPDATE messages SET body=NULL,archive_key=(SELECT object_key FROM archives);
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
    fn indexed_search_matches_a_full_scan(
        rooms in prop::sample::select(vec![2i64, 200, 201, 202, 230]),
        rows in prop::collection::vec((
            0..3usize, 1..3i64, "[你好世aAbBİ😂 1]{1,8}", prop::option::of("[你好aB😂]{1,6}"), 0..8u8
        ), 60..160),
        queries in prop::collection::vec(("[你好世aAbBİ😂 1]{1,3}", 0..8u8), 1..6),
        cleared in 0..20i64,
        step in 1..20i64
    ) {
        let cleared = cleared * step;
        let (mut state, _inbox) = room();
        let archives = tempfile::tempdir().unwrap();
        crate::storage::register_functions(&state.db, Some(archives.path().canonicalize().unwrap())).unwrap();
        let tx = state.db.transaction().unwrap();
        for id in 2..=rooms {
            tx.execute("INSERT INTO conversations(id,kind,title,owner_id,activity) VALUES(?,'group','x',2,1)", [id]).unwrap();
            // 第 2 个会话只有用户 2，其中的内容不能被用户 1 搜到。
            tx.execute("INSERT INTO conversation_members(conversation_id,user_id) SELECT ?1,id FROM users WHERE id=2 OR ?1>2", [id]).unwrap();
        }
        tx.execute("INSERT INTO archives(month,state,updated_at) VALUES('2026-01','complete',1)", []).unwrap();
        let key: String = tx.query_row("SELECT object_key FROM archives", [], |r| r.get(0)).unwrap();
        let month = rusqlite::Connection::open(archives.path().join(format!("{key}.sqlite3"))).unwrap();
        month.execute_batch("BEGIN;CREATE TABLE messages(id INTEGER PRIMARY KEY,body TEXT NOT NULL)").unwrap();
        let mut expected = Vec::new();
        for (index, (room, sender, text, caption, fate)) in rows.into_iter().enumerate() {
            let id = (index as i64 + 1) * step;
            let conversation = [1, 2, rooms][room];
            let mut body = text;
            tx.execute("INSERT INTO messages(id,conversation_id,sender_id,body,caption,created_at) VALUES(?1,?2,?3,?4,?5,?1)",
                rusqlite::params![id, conversation, sender, body, caption]).unwrap();
            if fate == 1 {
                tx.execute("UPDATE messages SET body='',caption=NULL,deleted=1 WHERE id=?", [id]).unwrap();
                continue;
            }
            if fate == 2 {
                body = body.chars().rev().collect::<String>() + "好a";
                tx.execute("UPDATE messages SET body=?,edited_at=1 WHERE id=?", rusqlite::params![body, id]).unwrap();
            }
            if fate == 3 {
                month.execute("INSERT INTO messages VALUES(?,?)", rusqlite::params![id, body]).unwrap();
                tx.execute("UPDATE messages SET body=NULL,archive_key=? WHERE id=?", rusqlite::params![key, id]).unwrap();
            }
            if conversation != 2 && (conversation != 1 || id > cleared) {
                expected.push((id, conversation, sender, body, caption.unwrap_or_default()));
            }
        }
        tx.execute("UPDATE conversation_members SET cleared_message_id=? WHERE conversation_id=1 AND user_id=1", [cleared]).unwrap();
        tx.commit().unwrap();
        month.execute_batch("COMMIT").unwrap();
        expected.reverse();
        for (query, filter) in &queries {
            let folded = crate::storage::lower(query);
            let matching = |scope: Option<i64>, sender: Option<i64>, start: i64| {
                expected
                    .iter()
                    .filter(|(id, conversation, from, body, caption)| {
                        scope.is_none_or(|c| c == *conversation)
                            && sender.is_none_or(|s| s == *from)
                            && *id >= start
                            && [body, caption].into_iter().any(|t| crate::storage::lower(t).contains(&folded))
                    })
                    .map(|row| row.0)
                    .collect::<Vec<_>>()
            };
            let mut request = json!({"query":query});
            let scope = (filter & 1 != 0).then_some(1);
            let sender = (filter & 2 != 0).then_some(2);
            let start = if filter & 4 != 0 { 30 * step } else { 1 };
            if let Some(c) = scope { request["conversation"] = json!(c); }
            if let Some(s) = sender { request["sender"] = json!(s); }
            if start > 1 { request["start"] = json!(start); }
            let mut found = Vec::new();
            loop {
                let page = call(&mut state, 1, "search_all_messages", request.clone()).unwrap();
                found.extend(page["messages"].as_array().unwrap().iter().map(|m| m["id"].as_i64().unwrap()));
                if page["next_before"].is_null() { break; }
                request["before"] = page["next_before"].clone();
            }
            prop_assert_eq!(found, matching(scope, sender, start), "{} {}", query, filter);

            let mut request = json!({"conversation":1,"query":query});
            let mut found = Vec::new();
            loop {
                let page = call(&mut state, 1, "search_messages", request.clone()).unwrap();
                let mut ids = page["messages"].as_array().unwrap().iter().map(|m| m["id"].as_i64().unwrap()).collect::<Vec<_>>();
                ids.reverse();
                found.extend(ids);
                if page["has_more"] == false { break; }
                request["before"] = json!(found.last().unwrap());
            }
            prop_assert_eq!(found, matching(Some(1), None, 1), "{}", query);
        }
        state.db.execute("DELETE FROM message_index", []).unwrap();
        for (query, _) in &queries {
            let page = call(&mut state, 1, "search_all_messages", json!({"conversation":1,"query":query})).unwrap();
            if query.chars().count() > 1 {
                prop_assert_eq!(&page["messages"], &json!([]), "两个字符以上必须使用索引");
            }
        }
    }

    #[test]
    fn descending_search_matches_visible_rows_across_pages(
        step in 1..21i64, joined in 0..25i64, cleared in 0..25i64,
        scope in any::<bool>(), high in any::<bool>(),
        hidden_hits in prop::sample::select(vec![0i64, 128, 129]),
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
        for id in 1..=hidden_hits {
            tx.execute("INSERT INTO messages(id,conversation_id,sender_id,body,created_at) VALUES(?,2,2,'needle',1)", [id]).unwrap();
        }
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
            for count in [1, 0] {
                let result = call(&mut state, 1, method, params.clone()).unwrap();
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
                    seen: Default::default(),
                },
                events: tx,
                close: watch::channel(Status::Connected).0,
            },
        );
        let result = state.transaction(1, |ctx, _| {
            for (index, &(user, all)) in events.iter().enumerate() {
                let params = json!({"index":index});
                if all {
                    ctx.notify_all([user], "event", params);
                } else {
                    ctx.notify([user], "event", params);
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
        let received = |rx: &mut mpsc::Receiver<Utf8Bytes>| {
            std::iter::from_fn(|| rx.try_recv().ok())
                .map(|text| serde_json::from_str::<Value>(&text).unwrap())
                .map(|v| v["params"]["index"].as_u64().unwrap())
                .collect::<Vec<_>>()
        };
        prop_assert_eq!(received(&mut original), want);
        prop_assert_eq!(received(&mut other), want_other);
    }
}
