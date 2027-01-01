use super::*;
use ::image::{ImageFormat, Rgba, RgbaImage};
use std::{io::Cursor, time::Duration};
use tokio::time::timeout;

async fn login(username: String) -> (Client, tokio::sync::mpsc::Receiver<Event>, i64) {
    let server = std::env::var("CHAT_TEST_URL").expect("设置 CHAT_TEST_URL 指定本机隔离服务");
    assert!(server.starts_with("ws://127.0.0.1:") || server.starts_with("wss://127.0.0.1:"));
    let (client, events) = Client::connect(Login {
        server,
        username,
        password: "pass".into(),
        register: true,
    })
    .unwrap();
    let mut events = events.into_inner();
    let user = timeout(Duration::from_secs(15), async {
        loop {
            match events.recv().await.expect("登录期间连接中断") {
                Event::Progress(_) => continue,
                Event::Online(user) => break user,
                event => panic!("登录期间收到意外事件 {event:?}"),
            }
        }
    })
    .await
    .unwrap();
    (client, events, user)
}

async fn call(client: &Client, method: &'static str, params: Value) -> Value {
    let (tx, rx) = oneshot::channel();
    client.submit(Command::Request(method, params, tx)).unwrap();
    timeout(Duration::from_secs(15), rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "需要 FFmpeg 和 CHAT_TEST_URL 指向隔离的聊天与 S3 服务"]
async fn avatars_and_aac_round_trip() {
    let nonce = now();
    let (alice, _events, a) = login(format!("a{nonce}")).await;
    let (bob, _other, b) = login(format!("b{nonce}")).await;
    call(&alice, "send_friend_request", json!({"user":b})).await;
    call(
        &bob,
        "respond_friend_request",
        json!({"user":a,"accept":true}),
    )
    .await;
    let chat = call(
        &alice,
        "create_group",
        json!({"title":"测试","members":[b]}),
    )
    .await;
    let room = chat["conversation"].as_i64().unwrap();
    let sender = alice.transfer().unwrap();
    let receiver = bob.transfer().unwrap();
    let mut image = Cursor::new(Vec::new());
    let mut color = 1u32;
    RgbaImage::from_fn(256, 256, |_, _| {
        color = color.wrapping_mul(1664525).wrapping_add(1013904223);
        Rgba(color.to_le_bytes())
    })
    .write_to(&mut image, ImageFormat::Png)
    .unwrap();
    let png = image.into_inner();
    assert!(png.len() > 32768);
    for (target, group, params) in [
        (Avatar::User(a), None, json!({})),
        (
            Avatar::Group(room),
            Some(room),
            json!({"conversation":room}),
        ),
    ] {
        let revision = sender.set_avatar(group, &png).await.unwrap();
        let received = receiver.avatar(target, 0).await.unwrap();
        assert_eq!(received.revision, revision);
        assert_eq!(received.data, png);
        call(&alice, "clear_avatar", params).await;
        let cleared = receiver.avatar(target, revision).await.unwrap();
        assert!(cleared.data.is_empty());
        assert!(cleared.revision > revision);
    }
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("silence.raw");
    let source = dir.path().join("sent.m4a");
    let target = dir.path().join("received.m4a");
    std::fs::write(&raw, [0; 32_000]).unwrap();
    let (duration, peaks) = voice::encode(&raw, &source).await.unwrap();
    assert_eq!(duration, 1000);
    let job = sender
        .stage_voice(room, 0, &source, duration, peaks.clone())
        .await
        .unwrap();
    let message = sender
        .resume(job, |_| {}, std::future::ready(()))
        .await
        .unwrap();
    assert_eq!(
        message["attachment"]["voice"],
        json!({"duration_ms":duration,"waveform":peaks})
    );
    receiver
        .download_voice(room, message["id"].as_i64().unwrap(), &target)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(&source).unwrap(),
        std::fs::read(&target).unwrap()
    );
    let decoded = rodio::Decoder::try_from(std::fs::File::open(target).unwrap()).unwrap();
    assert!(decoded.count() >= 16_000);
}
