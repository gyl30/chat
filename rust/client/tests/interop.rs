use chat_client::{Client, Command, Draft, Event, Login};
use serde_json::{Value, json};
use std::{fs, time::Duration};
use tokio::{sync::oneshot, time::timeout};
use tokio_stream::{StreamExt, wrappers::ReceiverStream};

async fn login(username: String, password: &str) -> (Client, ReceiverStream<Event>, i64) {
    let server = std::env::var("CHAT_TEST_URL").expect("请指定隔离服务的 CHAT_TEST_URL");
    assert!(server.starts_with("ws://127.0.0.1:") || server.starts_with("wss://127.0.0.1:"));
    let (client, mut events) = Client::connect(Login {
        server,
        username,
        password: password.into(),
        register: !password.is_empty(),
    })
    .unwrap();
    let id = timeout(Duration::from_secs(15), async {
        loop {
            if let Event::Online(id) = events.next().await.unwrap() {
                break id;
            }
        }
    })
    .await
    .unwrap();
    (client, events, id)
}

async fn call(client: &Client, method: &'static str, p: Value) -> Value {
    let (tx, rx) = oneshot::channel();
    client.submit(Command::Request(method, p, tx)).unwrap();
    timeout(Duration::from_secs(15), rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "用 CHAT_TEST_URL 指定本机隔离的聊天与 S3 服务"]
async fn desktop_session_and_multipart_upload() {
    let nonce = rand::random::<u32>();
    let username = format!("a{nonce}");
    let (a, mut events, alice) = login(username.clone(), "pass").await;
    let (b, mut peer, bob) = login(format!("b{nonce}"), "pass").await;
    call(&a, "send_friend_request", json!({"user":bob})).await;
    call(
        &b,
        "respond_friend_request",
        json!({"user":alice,"accept":true}),
    )
    .await;
    let room = call(&a, "open_direct_conversation", json!({"user":bob})).await["conversation"]
        .as_i64()
        .unwrap();
    let draft = Draft {
        conversation: room,
        text: "来自 Rust".into(),
        edited: 1,
        ..Draft::default()
    };
    a.submit(Command::Save(draft.clone())).unwrap();
    a.submit(Command::Send(draft.message(), Some(draft)))
        .unwrap();
    let receipt = timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Reply {
                method: "send_message",
                result,
                ..
            } = events.next().await.unwrap()
            {
                break result;
            }
        }
    })
    .await
    .unwrap();
    let reply = receipt["id"].as_i64().unwrap();
    timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Notification(method, m) = peer.next().await.unwrap()
                && method == "message"
            {
                assert_eq!(m["text"], "来自 Rust");
                assert_eq!(m["id"], reply);
                break;
            }
        }
    })
    .await
    .unwrap();
    drop(a);
    drop(events);
    let (a, mut stream, restored) = login(username.clone(), "").await;
    assert_eq!(alice, restored);
    let messages = call(&a, "get_messages", json!({"conversation":room})).await;
    assert_eq!(messages["messages"].as_array().unwrap().len(), 1);
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("分片.bin");
    let target = dir.path().join("保存.bin");
    let bytes = vec![31; 16 * 1024 * 1024 + 3];
    fs::write(&original, &bytes).unwrap();
    let job = chat_client::Upload::prepare(room, reply, &original, Some("分片测试".into()))
        .await
        .unwrap();
    let upload = job.id;
    {
        let transfer = a.transfer().unwrap();
        tokio::select! {
            result=transfer.resume(job,|_|{},std::future::ready(()))=>panic!("未报告分片进度：{result:?}"),
            _=async {
                loop {
                    if let Event::Uploads(tasks)=stream.next().await.unwrap() && tasks.iter().any(|u|u.id==upload && u.confirmed==16*1024*1024) {break}
                }
            }=>{}
        }
    }
    assert_eq!(
        call(&a, "pause_attachment", json!({"upload":upload})).await["paused"],
        true
    );
    drop(a);
    drop(stream);
    let (a, mut stream, _) = login(username.clone(), "").await;
    let job = timeout(Duration::from_secs(5), async {
        loop {
            if let Event::Uploads(tasks) = stream.next().await.unwrap() {
                break tasks.into_iter().find(|u| u.id == upload).unwrap();
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(job.confirmed, 16 * 1024 * 1024);
    let result = a
        .transfer()
        .unwrap()
        .resume(job.clone(), |_| {}, std::future::ready(()))
        .await
        .unwrap();
    assert_eq!(result["caption"], "分片测试");
    assert_eq!(result["reply"]["id"], reply);
    let mid = result["id"].as_i64().unwrap();
    b.transfer()
        .unwrap()
        .download(room, mid, &target)
        .await
        .unwrap();
    assert_eq!(fs::read(&target).unwrap(), bytes);
    let bundle = call(
        &a,
        "send_message",
        json!({
            "conversation":room,"bundle":[reply,mid],"client_id":rand::random_range(1..=i64::MAX)
        }),
    )
    .await;
    let parent = bundle["id"].as_i64().unwrap();
    let page = call(
        &b,
        "get_forwarded_messages",
        json!({"conversation":room,"message":parent}),
    )
    .await;
    let item = &page["items"][1];
    assert_eq!(item["filename"], "分片.bin");
    let position = item["position"].as_i64().unwrap();
    fs::remove_file(&target).unwrap();
    let transfer = b.transfer().unwrap();
    assert!(
        transfer
            .download_item(room, parent, Some(position), &target, 10)
            .await
            .is_err()
    );
    assert!(!target.exists());
    let source = chat_client::DownloadSource {
        conversation: room,
        message: parent,
        item: Some(position),
    };
    let mut sizes = vec![];
    let verified = transfer
        .stage_download(source, &target, u64::MAX, |done, total| {
            assert_eq!(total, bytes.len() as u64);
            sizes.push(done);
        })
        .await
        .unwrap();
    assert_eq!(sizes.first(), Some(&0));
    assert!(sizes.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(sizes.last(), Some(&(bytes.len() as u64)));
    assert!(!target.exists());
    verified.persist_noclobber(&target).unwrap();
    assert_eq!(fs::read(target).unwrap(), bytes);
    let hits = call(
        &b,
        "search_all_messages",
        json!({
            "conversation":room,"category":"files","sender":alice,"query":"分片测试"
        }),
    )
    .await;
    assert_eq!(hits["messages"][0]["id"], mid);

    // 同一设备可以取消已获得分片授权的上传。取消后应同时移除服务端任务。
    let aborted = chat_client::Upload::prepare(room, 0, &original, None)
        .await
        .unwrap();
    let id = aborted.id;
    let (tx, rx) = oneshot::channel();
    a.submit(Command::Upload(aborted, tx)).unwrap();
    rx.await.unwrap().unwrap();
    let grant = call(
        &a,
        "begin_attachment",
        json!({
            "conversation": room, "client_id": id, "size": bytes.len(),
            "filename": "分片.bin", "media_type": "application/octet-stream",
            "checksum": format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes))
        }),
    )
    .await;
    assert_eq!(grant["upload"], id);
    let params = json!({"upload":id});
    assert_eq!(
        call(&a, "cancel_attachment", params.clone()).await["cancelled"],
        true
    );
    let (tx, rx) = oneshot::channel();
    a.submit(Command::Request("query_attachment", params, tx))
        .unwrap();
    assert!(
        timeout(Duration::from_secs(5), rx)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );

    // 模拟服务端发布成功、客户端在收到完成回执前关闭。恢复时原文件已被用户移动。
    let mut completed = job;
    completed.confirmed = completed.size;
    let mut unsent = completed.clone();
    unsent.id = upload.checked_add(1).unwrap_or(1);
    let unsent_id = unsent.id;
    for job in [completed, unsent] {
        let (tx, rx) = oneshot::channel();
        a.submit(Command::Upload(job, tx)).unwrap();
        rx.await.unwrap().unwrap();
    }
    fs::remove_file(original).unwrap();
    drop(a);
    drop(stream);
    let (a, mut stream, _) = login(username, "").await;
    timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Uploads(tasks) = stream.next().await.unwrap()
                && tasks.len() == 1
            {
                assert_eq!(tasks[0].id, unsent_id);
                break;
            }
        }
    })
    .await
    .unwrap();

    // 请求还未抵达服务端时取消，也应当清除对应的本地任务。
    call(&a, "cancel_attachment", json!({"upload":unsent_id})).await;
    timeout(Duration::from_secs(5), async {
        loop {
            if let Event::Uploads(tasks) = stream.next().await.unwrap()
                && tasks.is_empty()
            {
                break;
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "用 CHAT_TEST_URL 指定本机隔离的聊天服务，创建并删除临时频道"]
async fn channel_history_and_anonymous_vote() {
    use chat_client::channel::ChannelPage;
    let nonce = rand::random::<u32>();
    let (owner, _owner_events, owner_id) = login(format!("source{nonce}"), "pass").await;
    let (reader, _reader_events, _) = login(format!("reader{nonce}"), "pass").await;
    let title = format!("Rust 开发日志 {nonce}");
    let id = call(&owner, "create_channel", json!({"title":title})).await["conversation"]
        .as_i64()
        .unwrap();
    let params = json!({"conversation":id});
    let page: ChannelPage =
        serde_json::from_value(call(&reader, "list_channels", json!({"query":title})).await)
            .unwrap();
    assert_eq!(page.channels.len(), 1);
    assert_eq!(page.channels[0].owner, owner_id);
    assert_eq!(page.channels[0].owner_username, format!("source{nonce}"));
    assert!(!page.channels[0].subscribed);
    let poll=call(&owner,"send_message",json!({
        "conversation":id,"client_id":1,"text":"想先了解哪个功能？","poll_options":["搜索","文件"],
        "poll_settings":{"anonymous":true,"multiple":false,"correct":0,"explanation":""}
    })).await;
    assert_eq!(
        call(&reader, "subscribe_channel", params.clone()).await["changed"],
        true
    );
    assert_eq!(
        call(&reader, "subscribe_channel", params.clone()).await["changed"],
        false
    );
    let history = call(&reader, "get_messages", params.clone()).await;
    assert_eq!(history["messages"][0]["id"], poll["id"]);
    let (reply, rx) = oneshot::channel();
    reader
        .submit(Command::Request(
            "send_message",
            json!({"conversation":id,"client_id":1,"text":"订阅者不能发布"}),
            reply,
        ))
        .unwrap();
    assert!(
        timeout(Duration::from_secs(10), rx)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    call(
        &reader,
        "vote_poll",
        json!({"conversation":id,"message":poll["id"],"choices":1}),
    )
    .await;
    let history = call(&owner, "get_messages", params.clone()).await;
    assert_eq!(history["messages"][0]["poll"]["participants"], 1);
    assert_eq!(history["messages"][0]["poll"]["anonymous"], true);
    assert_eq!(
        call(&reader, "unsubscribe_channel", params.clone()).await["changed"],
        true
    );
    assert_eq!(
        call(&owner, "delete_channel", params).await["changed"],
        true
    );
    let page = call(&reader, "list_channels", json!({"query":title})).await;
    assert_eq!(page["channels"], json!([]));
}
