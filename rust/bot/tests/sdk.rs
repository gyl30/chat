use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use chat_bot::{Bot, BotError, Message, Receive};
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[tokio::test]
async fn sdk_replays_the_same_request_and_exposes_server_errors() -> anyhow::Result<()> {
    let router = Router::new().route(
        "/api/v1/bot/sendMessage",
        post(|headers: HeaderMap, Json(input): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer TEST_ONLY");
            assert_eq!(headers["x-chat-conversation"], "44");
            assert_eq!(headers["idempotency-key"], "status-1");
            assert_eq!(input, json!({"text":"状态","markdown":false,"reply_to":17}));
            (
                StatusCode::CONFLICT,
                Json(json!({"ok":false,"error":"conflict"})),
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let bot = Bot::new(&format!("http://{}", listener.local_addr()?), "TEST_ONLY")?;
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let message = Message {
        conversation: Some(44),
        key: Some("status-1".into()),
        reply_to: Some(17),
        ..Message::new("状态")
    };
    for _ in 0..2 {
        let error = bot.send(message.clone()).await.unwrap_err();
        let api = error.downcast_ref::<BotError>().unwrap();
        assert_eq!(api.status, 409);
        assert_eq!(api.code.as_deref(), Some("conflict"));
        assert_eq!(
            error.downcast_ref::<reqwest::Error>().unwrap().status(),
            Some(StatusCode::CONFLICT)
        );
        assert!(!format!("{error:?}").contains("TEST_ONLY"));
    }
    Ok(())
}

#[tokio::test]
async fn sdk_validates_origin_and_cursor() {
    for url in [
        "file:///tmp/",
        "https://me@example.org",
        "http://example.org/path",
    ] {
        assert!(Bot::new(url, "test").is_err());
    }
    assert!(Bot::new("http://localhost", "a\nb").is_err());
    let bot = Bot::new("http://127.0.0.1:1", "test").unwrap();
    let error = bot
        .receive(Receive {
            timeout: 31,
            ..Receive::default()
        })
        .await
        .unwrap_err();
    assert!(error.downcast_ref::<reqwest::Error>().is_none());
}
