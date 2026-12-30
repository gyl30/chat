use super::tests::{Peer, event, with_session_at};
use super::*;
use crate::conversations::ListUpdate;
use futures_util::StreamExt;
use tokio::net::TcpListener;

fn room(id: i64, revision: i64, last: i64) -> Value {
    json!({"id":id,"kind":"group","revision":revision,"activity":last,"unread":0,"hidden":false,
        "last":{"id":last,"from":2,"revision":revision,"text":format!("第 {last} 条")}})
}

fn message(id: i64, revision: i64, text: &str) -> Value {
    json!({"id":id,"conversation":7,"from":2,"username":"alice","nickname":"","revision":revision,
        "timestamp":id,"content":"message","text":text,"deleted":false,"edited_at":null,
        "reaction_revision":0,"reactions":[],"reply":null})
}

fn edited(id: i64, revision: i64, text: &str) -> Value {
    let mut row = message(id, revision, text);
    row["edited_at"] = revision.into();
    row
}

fn quoting(id: i64, revision: i64, quoted: i64) -> Value {
    let mut row = message(id, revision, "回复");
    row["reply"] = json!({"id":quoted,"from":2,"username":"alice","text":"原文","edited_at":null,"deleted":false});
    row
}

fn page(revision: i64, reset: bool, messages: &[Value]) -> Value {
    json!({"revision":revision,"reset":reset,"has_more":false,"has_newer":false,"visible_after":0,
        "hidden":false,"first_unread":null,"messages":messages,"read_positions":[]})
}

fn ids(page: &Value) -> Vec<i64> {
    page["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_i64().unwrap())
        .collect()
}

async fn answer(peer: &mut Peer, request: &Value, result: Value) {
    peer.send(json!({"id":request["id"],"result":result})).await;
}

async fn notify(peer: &mut Peer, method: &str, params: Value) {
    peer.send(json!({"method":method,"params":params})).await;
}

fn call(tx: &Sender<Command>, method: &'static str, params: Value) {
    tx.try_send(Command::Call(method, params)).unwrap();
}

fn open(tx: &Sender<Command>) {
    call(tx, "get_messages", json!({"conversation":7}));
}

async fn list(rx: &mut Receiver<Event>) -> ListUpdate {
    loop {
        if let Event::Conversations(update) = rx.recv().await.unwrap() {
            return update;
        }
    }
}

async fn entry(rx: &mut Receiver<Event>) -> Value {
    loop {
        if let Event::Conversation(entry) = rx.recv().await.unwrap() {
            return entry;
        }
    }
}

async fn stored(rx: &mut Receiver<Event>) -> Value {
    loop {
        match event(rx).await.unwrap() {
            Event::StoredPage { result, .. } => return result,
            Event::Reply { .. } => panic!("应先显示本地内容"),
            _ => {}
        }
    }
}

async fn reply(rx: &mut Receiver<Event>, expected: &str) -> Value {
    loop {
        match event(rx).await.unwrap() {
            Event::Reply { method, result, .. } if method == expected => return result,
            Event::CallFailed { reason, .. } => panic!("{reason}"),
            _ => {}
        }
    }
}

/// 登录并同步出一个会话，其中的消息已保存到本地，游标为 `revision`。
async fn seeded(
    listener: &TcpListener,
    tx: &Sender<Command>,
    rx: &mut Receiver<Event>,
    revision: i64,
    messages: &[Value],
) -> Peer {
    let mut peer = Peer::accept(listener, "authenticate").await;
    let sync = peer.request("sync").await;
    assert_eq!(sync["params"], json!({"since":0}));
    let last = messages.last().map_or(0, |m| m["id"].as_i64().unwrap());
    peer.synced(
        &sync,
        json!({"revision":revision,"conversations":[room(7, revision, last)]}),
    )
    .await;
    assert!(list(rx).await.settled);
    open(tx);
    let request = peer.request("get_messages").await;
    assert_eq!(request["params"], json!({"conversation":7,"since":0}));
    answer(&mut peer, &request, page(revision, true, messages)).await;
    assert_eq!(ids(&reply(rx, "get_messages").await).len(), messages.len());
    peer
}

/// 不带密码启动，服务器没有应答。
async fn offline_start(dir: &std::path::Path) -> (Sender<Command>, Receiver<Event>, impl Drop) {
    struct Stop(tokio::task::JoinHandle<()>);
    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let store = Store::at(dir).unwrap();
    let (events, rx) = tokio::sync::mpsc::channel(64);
    let (tx, commands) = tokio::sync::mpsc::channel(64);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let login = Login {
        server: format!("ws://{}", listener.local_addr().unwrap()),
        username: "test".into(),
        password: String::new(),
        register: false,
    };
    drop(listener);
    let task = tokio::task::spawn_local(async move {
        let _ = Session::new(store, commands, &events).run(login).await;
    });
    (tx, rx, Stop(task))
}

async fn local(test: impl Future<Output = ()>) {
    tokio::task::LocalSet::new().run_until(test).await;
}

#[tokio::test]
async fn independent_requests_do_not_wait_for_each_other() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        call(&tx, "get_contacts", json!({}));
        call(&tx, "list_channels", json!({"query":"甲"}));
        call(&tx, "list_channels", json!({"query":"乙"}));
        let contacts = peer.request("get_contacts").await;
        let first = peer.request("list_channels").await;
        let second = peer.request("list_channels").await;
        answer(&mut peer, &second, json!({"channels":["乙"]})).await;
        answer(&mut peer, &contacts, json!({"users":[]})).await;
        assert_eq!(reply(&mut rx, "get_contacts").await["users"], json!([]));
        answer(&mut peer, &first, json!({"channels":["甲"]})).await;
        for expected in ["甲", "乙"] {
            let page = reply(&mut rx, "list_channels").await;
            assert_eq!(page["channels"][0], expected, "同一方法按请求顺序返回");
        }
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn cursors_only_move_with_their_data() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = seeded(&listener, &tx, &mut rx, 5, &[message(1, 5, "一")]).await;
        notify(&mut peer, "message", message(2, 9, "二")).await;
        assert_eq!(entry(&mut rx).await["last"]["id"], 2);
        drop(peer);
        let mut peer = Peer::accept(&listener, "resume_session").await;
        let sync = peer.request("sync").await;
        assert_eq!(sync["params"]["since"], 5, "实时消息不能推进游标");
        peer.synced(
            &sync,
            json!({"revision":10,"conversations":[room(7, 9, 2)]}),
        )
        .await;
        let refresh = peer.request("get_messages").await;
        assert_eq!(refresh["params"], json!({"conversation":7,"since":5}));
        answer(&mut peer, &refresh, page(10, false, &[message(2, 9, "二")])).await;
        // 后台刷新不发出事件，用随后的通知确认它已写入。
        notify(&mut peer, "presence", json!({"user":2,"online":true})).await;
        while !matches!(event(&mut rx).await, Some(Event::Notification(m, _)) if m == "presence") {}
        open(&tx);
        assert_eq!(ids(&stored(&mut rx).await), [1, 2]);
        let request = peer.request("get_messages").await;
        assert_eq!(request["params"]["since"], 10);
        answer(&mut peer, &request, page(10, false, &[])).await;
        assert_eq!(ids(&reply(&mut rx, "get_messages").await), [1, 2]);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn live_changes_win_over_older_replies() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let first = [message(1, 4, "一"), quoting(2, 5, 1)];
        let mut peer = seeded(&listener, &tx, &mut rx, 5, &first).await;
        open(&tx);
        let request = peer.request("get_messages").await;
        notify(&mut peer, "message_updated", edited(1, 9, "新稿")).await;
        answer(&mut peer, &request, page(6, false, &[edited(1, 6, "旧稿")])).await;
        let shown = reply(&mut rx, "get_messages").await;
        assert_eq!(shown["messages"][0]["text"], "新稿");
        assert_eq!(shown["messages"][1]["reply"]["text"], "新稿");

        tx.try_send(Command::Refresh).unwrap();
        let sync = peer.request("sync").await;
        notify(&mut peer, "message", message(3, 12, "三")).await;
        assert_eq!(entry(&mut rx).await["unread"], 1);
        peer.synced(
            &sync,
            json!({"revision":10,"conversations":[room(7, 9, 2)]}),
        )
        .await;
        let update = list(&mut rx).await;
        assert!(update.settled);
        assert_eq!(update.conversations[0]["last"]["id"], 3);
        assert_eq!(update.conversations[0]["unread"], 1);

        tx.try_send(Command::Refresh).unwrap();
        let sync = peer.request("sync").await;
        call(&tx, "mark_read", json!({"conversation":7,"message":3}));
        let read = peer.request("mark_read").await;
        answer(&mut peer, &read, json!({"message":3})).await;
        assert_eq!(entry(&mut rx).await["unread"], 0);
        let mut unread = room(7, 12, 3);
        unread["unread"] = 1.into();
        peer.synced(&sync, json!({"revision":12,"conversations":[unread]}))
            .await;
        assert_eq!(list(&mut rx).await.conversations[0]["unread"], 0);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn a_message_overtaking_the_first_page_is_fetched_again() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        let sync = peer.request("sync").await;
        peer.synced(&sync, json!({"revision":5,"conversations":[room(7, 5, 1)]}))
            .await;
        assert!(list(&mut rx).await.settled);
        open(&tx);
        let first = peer.request("get_messages").await;
        notify(&mut peer, "message", message(2, 6, "二")).await;
        answer(&mut peer, &first, page(5, true, &[message(1, 5, "一")])).await;
        let second = peer.request("get_messages").await;
        assert_eq!(second["params"], json!({"conversation":7,"since":5}));
        answer(&mut peer, &second, page(6, false, &[message(2, 6, "二")])).await;
        assert_eq!(ids(&reply(&mut rx, "get_messages").await), [1, 2]);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn a_replaced_database_drops_every_local_copy() {
    for reset in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        with_session_at(dir.path(), async |listener, tx, mut rx| {
            let mut peer = seeded(&listener, &tx, &mut rx, 50, &[message(1, 50, "旧库")]).await;
            tx.try_send(Command::Refresh).unwrap();
            let sync = peer.request("sync").await;
            assert_eq!(sync["params"]["since"], 50);
            let fresh = json!({"epoch":if reset {"e"} else {"新"},"reset":reset,"revision":3,
                "conversations":[room(8, 3, 0)]});
            peer.synced(&sync, fresh.clone()).await;
            if !reset {
                let again = peer.request("sync").await;
                assert_eq!(again["params"]["since"], 0);
                peer.synced(&again, fresh).await;
            }
            let update = list(&mut rx).await;
            assert!(update.replace && update.settled);
            assert_eq!(update.conversations.len(), 1);
            assert_eq!(update.conversations[0]["id"], 8);
            open(&tx);
            let request = peer.request("get_messages").await;
            assert_eq!(request["params"]["since"], 0);
            answer(&mut peer, &request, page(3, true, &[])).await;
            assert!(ids(&reply(&mut rx, "get_messages").await).is_empty());
            peer.logout_after(tx, rx).await;
        })
        .await;
    }
}

#[tokio::test]
async fn a_removed_conversation_takes_its_messages_along() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = seeded(&listener, &tx, &mut rx, 5, &[message(1, 5, "一")]).await;
        tx.try_send(Command::Refresh).unwrap();
        let sync = peer.request("sync").await;
        peer.synced(&sync, json!({"revision":6,"removed":[7]}))
            .await;
        assert_eq!(list(&mut rx).await.removed, [7]);
        open(&tx);
        let request = peer.request("get_messages").await;
        assert_eq!(request["params"]["since"], 0);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn cleared_history_is_not_shown_again() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let first = [message(1, 4, "一"), message(2, 5, "二")];
        let mut peer = seeded(&listener, &tx, &mut rx, 5, &first).await;
        open(&tx);
        let request = peer.request("get_messages").await;
        notify(
            &mut peer,
            "conversation_view",
            json!({"conversation":7,"action":"clear","through":1}),
        )
        .await;
        answer(&mut peer, &request, page(5, false, &[message(1, 5, "一")])).await;
        let shown = reply(&mut rx, "get_messages").await;
        assert_eq!(ids(&shown), [2]);
        assert_eq!(shown["has_more"], false);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn scrolling_back_asks_the_server_only_past_the_local_range() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let latest: Vec<_> = (101..=150).map(|id| message(id, id, "新")).collect();
        let mut peer = Peer::accept(&listener, "authenticate").await;
        open(&tx);
        let request = peer.request("get_messages").await;
        let mut result = page(150, true, &latest);
        result["has_more"] = true.into();
        answer(&mut peer, &request, result).await;
        assert_eq!(reply(&mut rx, "get_messages").await["has_more"], true);
        let before = |id: i64| json!({"conversation":7,"before":id});
        for _ in 0..2 {
            call(&tx, "get_messages", before(131));
            let shown = reply(&mut rx, "get_messages").await;
            assert_eq!(ids(&shown), (101..=130).collect::<Vec<_>>());
            assert_eq!(shown["has_more"], true);
        }
        call(&tx, "get_messages", before(101));
        let request = peer.request("get_messages").await;
        assert_eq!(request["params"], before(101));
        let older: Vec<_> = (95..=100).map(|id| message(id, id, "旧")).collect();
        answer(&mut peer, &request, page(0, false, &older)).await;
        assert_eq!(ids(&reply(&mut rx, "get_messages").await).len(), 6);
        call(&tx, "get_messages", before(101));
        let shown = reply(&mut rx, "get_messages").await;
        assert_eq!(ids(&shown), (95..=100).collect::<Vec<_>>());
        assert_eq!(shown["has_more"], false);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn an_unread_position_outside_the_local_range_is_fetched() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        call(
            &tx,
            "get_messages",
            json!({"conversation":7,"capture_unread":true}),
        );
        let request = peer.request("get_messages").await;
        assert_eq!(
            request["params"],
            json!({"conversation":7,"since":0,"capture_unread":true})
        );
        let mut latest = page(9, true, &[message(80, 9, "新")]);
        latest["has_more"] = true.into();
        latest["first_unread"] = 20.into();
        answer(&mut peer, &request, latest).await;
        assert_eq!(ids(&stored(&mut rx).await), [80]);
        let request = peer.request("get_messages").await;
        assert_eq!(request["params"], json!({"conversation":7,"around":20}));
        let mut around = page(0, false, &[message(20, 2, "未读")]);
        around["has_newer"] = true.into();
        answer(&mut peer, &request, around).await;
        let shown = reply(&mut rx, "get_messages").await;
        assert_eq!(ids(&shown), [20]);
        assert_eq!(shown["first_unread"], 20);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn overlapping_changes_share_one_more_sync() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        let sync = peer.request("sync").await;
        for _ in 0..3 {
            notify(&mut peer, "contacts_changed", json!({})).await;
        }
        for _ in 0..3 {
            while !matches!(event(&mut rx).await, Some(Event::Notification(..))) {}
        }
        peer.synced(&sync, json!({"revision":4})).await;
        assert!(!list(&mut rx).await.settled);
        let again = peer.request("sync").await;
        assert_eq!(again["params"]["since"], 4);
        peer.synced(&again, json!({"revision":4})).await;
        assert!(list(&mut rx).await.settled);
        call(&tx, "get_contacts", json!({}));
        assert_eq!(peer.next().await["method"], "get_contacts");
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn mute_deadlines_are_shown_in_local_time() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        let sync = peer.request("sync").await;
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
        let mut muted = room(7, 3, 1);
        muted["speech_until"] = (now + 3_600_000 + 10_000).into();
        peer.synced(
            &sync,
            json!({"server_time":now + 3_600_000,"conversations":[muted]}),
        )
        .await;
        let until = list(&mut rx).await.conversations[0]["speech_until"]
            .as_i64()
            .unwrap();
        assert!((until - now - 10_000).abs() < 5_000);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn a_long_list_arrives_in_pages_and_ends_complete() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        let sync = peer.request("sync").await;
        peer.synced(
            &sync,
            json!({"revision":3,"more":true,"conversations":[room(1, 3, 9)]}),
        )
        .await;
        let sync = peer.request("sync").await;
        assert_eq!(sync["params"]["since"], 3);
        peer.synced(&sync, json!({"revision":5,"conversations":[room(2, 5, 4)]}))
            .await;
        let first = list(&mut rx).await;
        assert!(!first.replace && !first.settled);
        let whole = list(&mut rx).await;
        assert!(whole.replace && whole.settled);
        let order: Vec<_> = whole.conversations.iter().map(|c| &c["id"]).collect();
        assert_eq!(order, [1, 2]);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn an_offline_start_shows_the_stored_list_and_messages() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let first = [message(1, 4, "一"), message(2, 5, "二")];
        let mut peer = seeded(&listener, &tx, &mut rx, 5, &first).await;
        drop(tx);
        // 等客户端断开后才能停止接收事件。
        while let Some(Ok(_)) = peer.0.next().await {}
    })
    .await;
    local(async {
        let (tx, mut rx, _stop) = offline_start(dir.path()).await;
        assert!(matches!(rx.recv().await, Some(Event::Restored(5))));
        let update = list(&mut rx).await;
        assert!(update.replace && !update.settled);
        assert_eq!(update.conversations[0]["last"]["text"], "第 2 条");
        while !matches!(rx.recv().await, Some(Event::Offline)) {}
        open(&tx);
        assert_eq!(ids(&reply(&mut rx, "get_messages").await), [1, 2]);
        call(&tx, "get_messages", json!({"conversation":8}));
        assert!(matches!(
            event(&mut rx).await,
            Some(Event::CallFailed {
                method: "get_messages",
                ..
            })
        ));
    })
    .await;
}

#[tokio::test]
async fn logging_out_erases_the_local_copy() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let first = [message(1, 5, "绝密内容")];
        let peer = seeded(&listener, &tx, &mut rx, 5, &first).await;
        peer.logout_after(tx, rx).await;
    })
    .await;
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        let secret = "绝密内容".as_bytes();
        assert!(!bytes.windows(secret.len()).any(|w| w == secret));
    }
    let mut store = Store::at(dir.path()).unwrap();
    assert_eq!(store.last_user().unwrap(), None);
    store.login(5, None).unwrap();
    assert!(store.replica().unwrap().1.is_empty());
}

#[tokio::test]
async fn a_renamed_member_is_renamed_in_the_pinned_message() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        let sync = peer.request("sync").await;
        let mut pinned = room(7, 5, 1);
        pinned["pinned_message"] = json!({"id":1,"from":3,"username":"bob","nickname":"旧名"});
        peer.synced(&sync, json!({"revision":5,"conversations":[pinned]}))
            .await;
        assert!(list(&mut rx).await.settled);
        notify(&mut peer, "profile_changed", json!({"user":3})).await;
        let sync = peer.request("sync").await;
        let person = json!({"id":3,"username":"bob","nickname":"新名","avatar_revision":0,"has_avatar":false});
        peer.synced(&sync, json!({"revision":6,"people":[person]}))
            .await;
        let update = list(&mut rx).await;
        assert_eq!(update.conversations[0]["pinned_message"]["nickname"], "新名");
        assert_eq!(update.conversations[0]["last"]["nickname"], Value::Null);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn scrolling_back_does_not_skip_messages_missed_while_offline() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let first = [message(1, 4, "一"), message(2, 5, "二")];
        let peer = seeded(&listener, &tx, &mut rx, 5, &first).await;
        drop(peer);
        let mut peer = Peer::accept(&listener, "resume_session").await;
        notify(&mut peer, "message", message(9, 19, "九")).await;
        entry(&mut rx).await;
        call(&tx, "get_messages", json!({"conversation":7,"around":6}));
        let around = peer.request("get_messages").await;
        assert_eq!(around["params"]["around"], 6);
        assert_eq!(peer.request("get_messages").await["params"]["since"], 5);
        answer(&mut peer, &around, page(0, false, &[message(6, 16, "六")])).await;
        assert_eq!(ids(&reply(&mut rx, "get_messages").await), [6]);
        call(&tx, "get_messages", json!({"conversation":7,"before":6}));
        let before = peer.request("get_messages").await;
        assert_eq!(before["params"], json!({"conversation":7,"before":6}));
        let missed: Vec<_> = (1..=5).map(|id| message(id, id, "旧")).collect();
        answer(&mut peer, &before, page(0, false, &missed)).await;
        assert_eq!(ids(&reply(&mut rx, "get_messages").await), [1, 2, 3, 4, 5]);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn an_older_page_overtaken_by_newer_changes_is_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let mut peer = Peer::accept(&listener, "authenticate").await;
        open(&tx);
        let request = peer.request("get_messages").await;
        let mut latest = page(10, true, &[message(8, 8, "八")]);
        latest["has_more"] = true.into();
        answer(&mut peer, &request, latest).await;
        reply(&mut rx, "get_messages").await;
        let before = json!({"conversation":7,"before":8});
        call(&tx, "get_messages", before.clone());
        open(&tx);
        let older = peer.request("get_messages").await;
        let changes = peer.request("get_messages").await;
        // 旧的一页读取于撤回之前，却在包含撤回的变化之后到达。
        let mut deleted = message(4, 12, "");
        deleted["deleted"] = true.into();
        answer(&mut peer, &changes, page(12, false, &[deleted.clone()])).await;
        answer(
            &mut peer,
            &older,
            page(0, false, &[message(4, 4, "已撤回的正文")]),
        )
        .await;
        reply(&mut rx, "get_messages").await;
        reply(&mut rx, "get_messages").await;
        call(&tx, "get_messages", before.clone());
        let again = peer.request("get_messages").await;
        assert_eq!(again["params"], before);
        answer(&mut peer, &again, page(0, false, &[deleted])).await;
        let shown = reply(&mut rx, "get_messages").await;
        assert_eq!(shown["messages"][0]["deleted"], true);
        peer.logout_after(tx, rx).await;
    })
    .await;
}

#[tokio::test]
async fn a_restored_server_backup_replaces_newer_local_messages() {
    let dir = tempfile::tempdir().unwrap();
    with_session_at(dir.path(), async |listener, tx, mut rx| {
        let first = [message(1, 4, "一"), message(2, 50, "备份之后")];
        let mut peer = seeded(&listener, &tx, &mut rx, 50, &first).await;
        open(&tx);
        let request = peer.request("get_messages").await;
        assert_eq!(request["params"]["since"], 50);
        answer(&mut peer, &request, page(20, true, &[message(1, 4, "一")])).await;
        assert_eq!(ids(&reply(&mut rx, "get_messages").await), [1]);
        peer.logout_after(tx, rx).await;
    })
    .await;
}
