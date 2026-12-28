use super::*;
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

struct Peer(WebSocketStream<TcpStream>);

impl Peer {
    async fn accept(listener: &TcpListener, method: &str) -> Self {
        let (socket, _) = listener.accept().await.unwrap();
        let mut peer = Self(accept_async(socket).await.unwrap());
        let login = peer.request(method).await;
        peer.send(
            json!({"id":login["id"],"result":{"authenticated":true,"user":5,"token":"test"}}),
        )
        .await;
        peer
    }

    async fn request(&mut self, method: &str) -> Value {
        let frame = time::timeout(Duration::from_secs(5), self.0.next())
            .await
            .expect("未收到预期的请求")
            .unwrap()
            .unwrap();
        let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!(value["method"], method);
        value
    }

    async fn message(&mut self, text: &str) -> Value {
        let request = self.request("send_message").await;
        assert_eq!(request["params"]["text"], text);
        request
    }

    async fn send(&mut self, mut frame: Value) {
        frame["jsonrpc"] = "2.0".into();
        self.0
            .send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
    }

    async fn logout(mut self, tx: Sender<Command>, mut rx: Receiver<Event>) {
        tx.send(Command::Logout).await.unwrap();
        let logout = self.request("logout_session").await;
        self.send(json!({"id":logout["id"],"result":{}})).await;
        assert!(matches!(rx.recv().await, Some(Event::LoggedOut(_))));
    }

    async fn acknowledge(&mut self, request: Value, id: i64) {
        let params = &request["params"];
        self.send(json!({"id":request["id"],"result":{"id":id,
            "client_id":params["client_id"],"conversation":params["conversation"]}}))
            .await;
    }
}

async fn with_session(test: impl AsyncFnOnce(TcpListener, Sender<Command>, Receiver<Event>)) {
    session_within(Duration::from_secs(12), test).await;
}

async fn session_within(
    limit: Duration,
    test: impl AsyncFnOnce(TcpListener, Sender<Command>, Receiver<Event>),
) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::at(dir.path()).unwrap();
    let (events, rx) = tokio::sync::mpsc::channel(64);
    let (tx, commands) = tokio::sync::mpsc::channel(64);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let login = Login {
        server: format!("ws://{}", listener.local_addr().unwrap()),
        username: "test".into(),
        password: "pass".into(),
        register: false,
    };
    let mut session = Session {
        store,
        sending: Default::default(),
        commands,
        events: &events,
    };
    let (result, ()) = time::timeout(limit, async {
        tokio::join!(session.run(login), test(listener, tx, rx))
    })
    .await
    .unwrap();
    assert!(result.is_ok());
}

#[tokio::test]
async fn independent_outbox_replies_survive_interleaving_and_reconnect() {
    with_session(async move |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        let queue = |room, text: &str| {
            tx.try_send(Command::Send(
                json!({"conversation":room,"text":text}),
                None,
            ))
            .unwrap()
        };
        queue(1, "a1");
        let first = peer.message("a1").await;
        queue(1, "a2");
        queue(2, "b1");
        queue(2, "b2");
        let other = peer.message("b1").await;
        tx.try_send(Command::Call("get_contacts", json!({})))
            .unwrap();
        let contacts = peer.request("get_contacts").await;
        peer.send(json!({"method":"contacts_changed","params":{}}))
            .await;
        peer.acknowledge(other, 11).await;
        peer.send(json!({"id":contacts["id"],"result":{"users":[]}}))
            .await;
        let second = peer.message("b2").await;
        peer.acknowledge(second, 12).await;
        peer.acknowledge(first, 13).await;
        let retry = peer.message("a2").await;
        drop(peer);
        let mut peer = Peer::accept(&listener, "resume_session").await;
        let resent = peer.message("a2").await;
        assert_eq!(resent["params"], retry["params"]);
        peer.acknowledge(resent, 14).await;
        let mut replies = Vec::new();
        let mut notified = false;
        let mut contacts_reply = false;
        while let Some(event) = rx.recv().await {
            match event {
                Event::Notification(method, _) if method == "contacts_changed" => notified = true,
                Event::Reply {
                    method: "get_contacts",
                    result,
                    ..
                } => contacts_reply = result["users"] == json!([]),
                Event::Reply {
                    method: "send_message",
                    result,
                    ..
                } => replies.push(result["id"].as_i64().unwrap()),
                Event::Outbox(items) if items.is_empty() && replies.len() == 4 => break,
                _ => {}
            }
        }
        assert!(notified && contacts_reply);
        assert_eq!(replies, [11, 12, 13, 14]);
        queue(1, "拒绝");
        queue(1, "同会话后续");
        queue(2, "不受影响");
        let rejected = peer.message("拒绝").await;
        let allowed = peer.message("不受影响").await;
        peer.send(json!({"id":rejected["id"],"error":{"code":-32015,"message":"Muted"}}))
            .await;
        peer.acknowledge(allowed, 15).await;
        loop {
            if let Some(Event::Outbox(items)) = rx.recv().await
                && items.len() == 2
                && items.iter().all(|p| p.failure().is_some())
            {
                assert!(items.iter().all(|p| p.params["conversation"] == 1));
                break;
            }
        }
        tx.try_send(Command::Send(json!({"conversation":3,"forward":27}), None))
            .unwrap();
        tx.try_send(Command::Send(
            json!({"conversation":3,"text":"正常回复","reply_to":42}),
            None,
        ))
        .unwrap();
        let invalid = peer.request("send_message").await;
        assert_eq!(invalid["params"]["forward"], 27);
        peer.send(
            json!({"id":invalid["id"],"error":{"code":-32006,"message":"Message unavailable"}}),
        )
        .await;
        let next = peer.message("正常回复").await;
        assert_eq!(next["params"]["reply_to"], 42);
        peer.acknowledge(next, 16).await;
        loop {
            if let Some(Event::Outbox(items)) = rx.recv().await
                && items.len() == 3
                && items.iter().all(|p| p.failure().is_some())
            {
                break;
            }
        }
        peer.logout(tx, rx).await;
    })
    .await;
}

async fn pending(rx: &mut Receiver<Event>) -> Vec<crate::Pending> {
    loop {
        if let Event::Outbox(items) = rx.recv().await.unwrap() {
            return items;
        }
    }
}

#[tokio::test]
async fn unavailable_text_stops_queued_replies_but_losing_admin_only_rejects_mention() {
    with_session(async move |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        assert!(pending(&mut rx).await.is_empty());
        for (text, all) in [("全员", true), ("普通回复", false), ("排队回复", false)] {
            tx.try_send(Command::Send(
                json!({"conversation":1,"text":text,"reply_to":42,"mention_all":all}),
                None,
            ))
            .unwrap();
            pending(&mut rx).await;
        }
        let mention = peer.message("全员").await;
        peer.send(json!({
            "id":mention["id"],"error":{"code":-32006,"message":"Conversation unavailable"}
        }))
        .await;
        let items = pending(&mut rx).await;
        assert!(items[0].failure().is_some());
        assert_eq!(items[1].state, OutboxState::Sending);
        assert_eq!(items[2].state, OutboxState::Queued);
        let plain = peer.message("普通回复").await;
        assert_eq!(plain["params"]["reply_to"], 42);
        peer.send(json!({
            "id":plain["id"],"error":{"code":-32006,"message":"Communication not allowed"}
        }))
        .await;
        let items = pending(&mut rx).await;
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|item| item.failure().is_some()));
        assert_eq!(items[0].params["reply_to"], 42);
        assert!(
            items[1..]
                .iter()
                .all(|item| item.params.get("reply_to").is_none())
        );
        tx.try_send(Command::Retry(items[2].id)).unwrap();
        let retry = peer.message("排队回复").await;
        assert!(retry["params"].get("reply_to").is_none());
        assert_eq!(retry["params"]["client_id"], items[2].id);
        peer.acknowledge(retry, 44).await;
        pending(&mut rx).await;
        assert_eq!(pending(&mut rx).await.len(), 2);
        peer.logout(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn removal_during_rpc_invalidates_replies_even_after_reconnect() {
    with_session(async move |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        assert!(pending(&mut rx).await.is_empty());
        for room in [1, 2] {
            tx.try_send(Command::Send(
                json!({"conversation":room,"reply_to":72,"text":"回复"}),
                None,
            ))
            .unwrap();
            pending(&mut rx).await;
            peer.message("回复").await;
        }
        tx.try_send(Command::Call("get_contacts", json!({})))
            .unwrap();
        peer.request("get_contacts").await;
        peer.send(json!({"method":"conversation","params":{"conversation":1,"removed":true}}))
            .await;
        drop(peer);
        let mut peer = Peer::accept(&listener, "resume_session").await;
        let still_ready = peer.message("回复").await;
        assert_eq!(still_ready["params"]["conversation"], 2);
        assert_eq!(still_ready["params"]["reply_to"], 72);
        peer.acknowledge(still_ready, 73).await;
        loop {
            let items = pending(&mut rx).await;
            if items.len() == 1 {
                assert_eq!(items[0].params["conversation"], 1);
                assert!(items[0].failure().is_some());
                assert!(items[0].params.get("reply_to").is_none());
                break;
            }
        }
        peer.logout(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn active_message_cannot_be_removed_or_retried_before_receipt() {
    with_session(async move |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        assert!(pending(&mut rx).await.is_empty());
        tx.try_send(Command::Send(
            json!({"conversation":1,"text":"发送中"}),
            None,
        ))
        .unwrap();
        let msg = peer.message("发送中").await;
        let initial = pending(&mut rx).await;
        assert_eq!(initial[0].state, OutboxState::Sending);
        assert!(initial[0].created.is_some_and(|t| t > 0));
        let id = initial[0].id;
        for command in [Command::Remove(id), Command::Retry(id)] {
            tx.try_send(command).unwrap();
            assert!(matches!(rx.recv().await, Some(Event::Error(_))));
        }
        drop(peer);
        let mut peer = Peer::accept(&listener, "resume_session").await;
        let retry = peer.message("发送中").await;
        assert_eq!(retry["params"], msg["params"]);
        peer.acknowledge(retry, 99).await;
        let offline = pending(&mut rx).await;
        assert_eq!(offline[0].state, OutboxState::Queued);
        assert_eq!(offline[0].created, initial[0].created);
        assert_eq!(pending(&mut rx).await[0].state, OutboxState::Sending);
        assert!(pending(&mut rx).await.is_empty());
        peer.logout(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn invalid_text_returns_draft_without_sending_or_clearing_it() {
    with_session(async move |listener, tx, mut rx| {
        let peer = Peer::accept(&listener, "authenticate").await;
        assert!(pending(&mut rx).await.is_empty());
        assert!(matches!(rx.recv().await, Some(Event::Uploads(_))));
        for (conversation, text) in [(0, "错误的会话"), (1, ""), (1, "输入\0错误")] {
            let draft = Draft {
                conversation,
                text: text.into(),
                edited: 1,
                ..Draft::default()
            };
            tx.try_send(Command::Send(draft.message(), Some(draft.clone())))
                .unwrap();
            assert!(matches!(rx.recv().await, Some(Event::QueueFailed(d, _)) if d == draft));
        }
        peer.logout(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn rejection_of_a_forward_poll_or_deleted_peer_does_not_discard_later_replies() {
    with_session(async move |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        assert!(pending(&mut rx).await.is_empty());
        let cases = [
            (json!({"forward":45}), -32006, "Conversation unavailable"),
            (json!({"bundle":[45,46]}), -32006, "Message unavailable"),
            (
                json!({"text":"选哪个","poll_options":["甲","乙"],
                "poll_settings":{"anonymous":true,"multiple":false,"correct":0,"explanation":""}}),
                -32006,
                "Conversation unavailable",
            ),
            (
                json!({"text":"对方已注销","reply_to":42}),
                -32022,
                "Account deleted",
            ),
        ];
        for (mut params, code, reason) in cases {
            params["conversation"] = 1.into();
            tx.try_send(Command::Send(params.clone(), None)).unwrap();
            let id = pending(&mut rx).await[0].id;
            params["client_id"] = id.into();
            let request = peer.request("send_message").await;
            assert_eq!(request["params"], params);
            tx.try_send(Command::Send(
                json!({"conversation":1,"text":"下一条","reply_to":42}),
                None,
            ))
            .unwrap();
            assert_eq!(pending(&mut rx).await.len(), 2);
            peer.send(json!({"id":request["id"],"error":{"code":code,"message":reason}}))
                .await;
            let failed = pending(&mut rx).await;
            assert!(failed[0].failure().is_some());
            assert_eq!(failed[0].params, params);
            assert!(failed[1].failure().is_none());
            let next = peer.message("下一条").await;
            assert_eq!(next["params"]["reply_to"], 42);
            peer.acknowledge(next, 51).await;
            assert_eq!(pending(&mut rx).await.len(), 1);
            tx.try_send(Command::Remove(id)).unwrap();
            assert!(pending(&mut rx).await.is_empty());
        }
        peer.logout(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn offline_retry_is_refused_but_removal_persists_on_reconnect() {
    with_session(async move |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        assert!(pending(&mut rx).await.is_empty());
        tx.try_send(Command::Send(
            json!({"conversation":1,"text":"已禁言"}),
            None,
        ))
        .unwrap();
        let id = pending(&mut rx).await[0].id;
        let request = peer.message("已禁言").await;
        peer.send(json!({"id":request["id"],"error":{"code":-32015,"message":"Muted"}}))
            .await;
        assert!(pending(&mut rx).await[0].failure().is_some());
        drop(peer);
        assert!(pending(&mut rx).await[0].failure().is_some());
        assert!(matches!(rx.recv().await, Some(Event::Offline)));
        tx.try_send(Command::Retry(id)).unwrap();
        assert!(matches!(rx.recv().await, Some(Event::Error(_))));
        tx.try_send(Command::Remove(id)).unwrap();
        assert!(pending(&mut rx).await.is_empty());
        tx.try_send(Command::Remove(id)).unwrap();
        assert!(matches!(rx.recv().await, Some(Event::Error(_))));
        let peer = Peer::accept(&listener, "resume_session").await;
        assert!(pending(&mut rx).await.is_empty());
        assert!(matches!(rx.recv().await, Some(Event::Uploads(_))));
        peer.logout(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn reconnect_clears_only_muted_replies_in_groups_left_offline() {
    with_session(async move |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        assert!(pending(&mut rx).await.is_empty());
        for (room, code) in [(1, -32015), (2, -32015), (3, -32022)] {
            tx.try_send(Command::Send(
                json!({"conversation":room,"text":"保留正文","reply_to":42}),
                None,
            ))
            .unwrap();
            pending(&mut rx).await;
            let request = peer.message("保留正文").await;
            peer.send(json!({"id":request["id"],"error":{"code":code,"message":"same text"}}))
                .await;
            assert!(pending(&mut rx).await.last().unwrap().failure().is_some());
        }
        drop(peer);
        let mut peer = Peer::accept(&listener, "resume_session").await;
        let scopes = peer.request("message_search_scopes").await;
        peer.send(json!({"id":scopes["id"],"result":[{"id":2,"name":"仍在群里"}]}))
            .await;
        let items = loop {
            let items = pending(&mut rx).await;
            if items[0].params.get("reply_to").is_none() {
                break items;
            }
        };
        assert_eq!(items.len(), 3);
        assert!(items[0].params.get("reply_to").is_none());
        assert_eq!(items[0].params["text"], "保留正文");
        assert!(items.iter().all(|p| p.failure().is_some()));
        assert!(items[1..].iter().all(|p| p.params["reply_to"] == 42));
        peer.logout(tx, rx).await;
    })
    .await;
}

async fn ready(rx: &mut Receiver<Event>) {
    while !matches!(rx.recv().await, Some(Event::Uploads(_))) {}
}

async fn stays_online(rx: &mut Receiver<Event>, seconds: u64) {
    let offline = async { while !matches!(rx.recv().await, Some(Event::Offline)) {} };
    assert!(
        time::timeout(Duration::from_secs(seconds), offline)
            .await
            .is_err(),
        "正常连接被误判为断开"
    );
}

#[tokio::test]
async fn silently_dead_connection_goes_offline_while_a_quiet_healthy_one_stays() {
    session_within(
        Duration::from_secs(150),
        async move |listener, tx, mut rx| {
            let mut peer = Peer::accept(&listener, "authenticate").await;
            ready(&mut rx).await;
            time::pause();
            // 对端只应答探测，不发送任何业务消息。
            tokio::select! {
                _ = peer.0.by_ref().for_each(async |_| {}) => panic!("客户端关闭了正常连接"),
                () = stays_online(&mut rx, 95) => {}
            }
            // 此后不再读取，套接字仍然打开，等同于服务器进程冻结。
            let frozen = time::Instant::now();
            let offline = async { while !matches!(rx.recv().await, Some(Event::Offline)) {} };
            time::timeout(Duration::from_secs(41), offline)
                .await
                .expect("连接已失去响应，客户端仍显示在线");
            assert!(frozen.elapsed() > Duration::from_secs(10));
            time::resume();
            let live = Peer::accept(&listener, "resume_session").await;
            ready(&mut rx).await;
            live.logout(tx, rx).await;
            drop(peer);
        },
    )
    .await;
}

#[tokio::test]
async fn any_frame_or_a_waiting_request_keeps_the_connection() {
    session_within(
        Duration::from_secs(150),
        async move |listener, tx, mut rx| {
            let mut peer = Peer::accept(&listener, "authenticate").await;
            ready(&mut rx).await;
            time::pause();
            // 对端来不及应答探测，但仍有其他消息到达。
            for _ in 0..2 {
                stays_online(&mut rx, 35).await;
                peer.send(json!({"method":"contacts_changed","params":{}}))
                    .await;
            }
            // 等待回复时只受请求自身的 30 秒期限约束。
            stays_online(&mut rx, 25).await;
            tx.try_send(Command::Call("get_contacts", json!({})))
                .unwrap();
            stays_online(&mut rx, 28).await;
            time::resume();
            while let Some(frame) = peer.0.next().await {
                if let Message::Text(text) = frame.unwrap() {
                    let request: Value = serde_json::from_str(&text).unwrap();
                    peer.send(json!({"id":request["id"],"result":{"users":[]}}))
                        .await;
                    break;
                }
            }
            assert!(matches!(
                rx.recv().await,
                Some(Event::Reply {
                    method: "get_contacts",
                    ..
                })
            ));
            peer.logout(tx, rx).await;
        },
    )
    .await;
}
