use super::{
    BUSY, Failure, REQUESTS, SendKind, UNAUTHORIZED, authorization, bots::Grant, keys::BotAction,
    send,
};
use crate::{Database, conversations, messages};
use axum::{
    Json,
    extract::{Path, Request},
    http::{Method, StatusCode},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::Semaphore,
    time::{Instant, sleep_until, timeout},
};

const INVALID_TOKEN: Failure = Failure(StatusCode::UNAUTHORIZED, "invalid_bot_token");
pub(super) const FORBIDDEN: Failure = Failure(StatusCode::FORBIDDEN, "bot_permission_denied");
const INVALID: Failure = Failure(StatusCode::BAD_REQUEST, "invalid_message");
static POLLS: Semaphore = Semaphore::const_new(128);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    message_id: i64,
    text: String,
    markdown: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    typing: bool,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: i64,
    session: String,
    phase: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    tasks: Vec<Entry>,
}

async fn body<T: DeserializeOwned>(req: Request) -> Result<T, Failure> {
    super::idempotency_key(req.headers())?;
    if !super::body::mime(&req).eq_ignore_ascii_case("application/json") {
        return Err(super::body::UNSUPPORTED);
    }
    let bytes = timeout(
        Duration::from_secs(30),
        axum::body::to_bytes(req.into_body(), chat_protocol::MAX_REQUEST_SIZE),
    )
    .await
    .map_err(|_| Failure(StatusCode::REQUEST_TIMEOUT, "timeout"))?
    .map_err(|_| Failure(StatusCode::PAYLOAD_TOO_LARGE, "too_large"))?;
    super::body::json_object(&bytes)
}

fn positive(value: &str) -> Option<i64> {
    value
        .bytes()
        .all(|c| c.is_ascii_digit())
        .then(|| value.parse().ok())
        .flatten()
        .filter(|id| *id > 0)
}

fn cursor(query: Option<&str>) -> Result<(i64, Duration, bool), Failure> {
    let mut extended = false;
    let invalid = Failure(StatusCode::BAD_REQUEST, "invalid_query");
    let (mut offset, mut seconds) = (None, None);
    if let Some(query) = query.filter(|s| !s.is_empty()) {
        for field in query.split('&') {
            let (name, value) = field.split_once('=').ok_or(invalid)?;
            if name == "scope" && value == "all" && !extended {
                extended = true;
                continue;
            }
            if !value.bytes().all(|c| c.is_ascii_digit()) {
                return Err(invalid);
            }
            match name {
                "offset" if offset.is_none() => offset = Some(value.parse().map_err(|_| invalid)?),
                "timeout" if seconds.is_none() => {
                    seconds = Some(value.parse().map_err(|_| invalid)?)
                }
                _ => return Err(invalid),
            }
        }
    }
    let wait = seconds.unwrap_or(0);
    if wait > 30 {
        return Err(invalid);
    }
    Ok((offset.unwrap_or(0), Duration::from_secs(wait), extended))
}

async fn updates(db: Database, grant: Grant, query: Option<&str>) -> Result<Json<Value>, Failure> {
    if !grant.bot.can_receive {
        return Err(FORBIDDEN);
    }
    let (offset, wait, extended) = cursor(query)?;
    let _permit = POLLS.try_acquire().map_err(|_| BUSY)?;
    let deadline = Instant::now() + wait;
    let grant = Arc::new(grant);
    loop {
        let current = Arc::clone(&grant);
        let rows = db
            .read(move |db| current.updates(db, offset, extended))
            .await?;
        if !rows.is_empty() || Instant::now() >= deadline {
            return Ok(Json(json!({"ok":true,"updates":rows})));
        }
        // 等待不占用读线程，下一次快照会再次验证密钥。
        sleep_until(deadline.min(Instant::now() + Duration::from_millis(500))).await;
    }
}

pub(crate) async fn request(
    db: Database,
    Path(method): Path<String>,
    req: Request,
) -> Result<Json<Value>, Failure> {
    handle(db, &method, req).await.map_err(|err| {
        if err == UNAUTHORIZED {
            INVALID_TOKEN
        } else {
            err
        }
    })
}

async fn handle(db: Database, method: &str, req: Request) -> Result<Json<Value>, Failure> {
    let digest = authorization(req.headers())?;
    if method == "getMe"
        && req.method() == Method::GET
        && !req.headers().contains_key("x-chat-conversation")
    {
        return Ok(Json(db.read(move |db| Grant::profile(db, &digest)).await?));
    }
    let grant = db.read(move |db| Grant::authenticate(db, &digest)).await?;
    let mut targets = req.headers().get_all("x-chat-conversation").iter();
    let conversation = match targets.next() {
        None => grant.sender.conversation,
        Some(value) if req.method() == Method::POST && targets.next().is_none() => {
            positive(value.to_str().map_err(|_| INVALID)?).ok_or(INVALID)?
        }
        _ => return Err(INVALID),
    };
    let kind = match (req.method(), method) {
        (&Method::POST, "setAgentState") => {
            if req.headers().contains_key("x-chat-conversation") {
                return Err(INVALID);
            }
            let _slot = REQUESTS.try_acquire().map_err(|_| BUSY)?;
            let snapshot: Snapshot = body(req).await?;
            let tasks = serde_json::to_string(&snapshot.tasks).map_err(|_| INVALID)?;
            return Ok(Json(
                db.run(move |state| grant.report(&mut state.db, &tasks))
                    .await?,
            ));
        }
        (&Method::GET, "getFile") => {
            let id = req
                .uri()
                .query()
                .and_then(|s| s.strip_prefix("message_id="))
                .and_then(positive)
                .ok_or(Failure(StatusCode::BAD_REQUEST, "invalid_query"))?;
            return Ok(Json(db.read(move |db| grant.file(db, id)).await?));
        }
        (&Method::GET, "getUpdates") => return updates(db, grant, req.uri().query()).await,
        (&Method::POST, "sendMessage") => SendKind::Message,
        (&Method::POST, "sendPhoto" | "sendDocument") if !grant.bot.can_upload => {
            return Err(FORBIDDEN);
        }
        (&Method::POST, "sendPhoto") => SendKind::Photo,
        (&Method::POST, "sendDocument") => SendKind::Document,
        (&Method::POST, "editMessage") => {
            let _slot = REQUESTS.try_acquire().map_err(|_| BUSY)?;
            let edit: Edit = body(req).await?;
            if edit.message_id <= 0 || edit.text.trim().is_empty() || edit.text.contains('\0') {
                return Err(INVALID);
            }
            let id = edit.message_id;
            db.run(move |state| {
                let publisher =
                    grant
                        .sender
                        .target(&state.db, conversation, BotAction::Edit(id))?;
                state.publish_as(&publisher, |ctx| {
                    conversations::can_send(ctx, conversation)?;
                    messages::change(ctx, conversation, id, Some(&edit.text), edit.markdown)
                })
            })
            .await?;
            return Ok(sent(conversation, id));
        }
        (&Method::POST, "sendChatAction") => {
            let _slot = REQUESTS.try_acquire().map_err(|_| BUSY)?;
            let action: Action = body(req).await?;
            db.run(move |state| {
                let publisher = grant
                    .sender
                    .target(&state.db, conversation, BotAction::Typing)?;
                state.publish_as(&publisher, |ctx| {
                    conversations::typing_event(ctx, conversation, action.typing)
                })
            })
            .await?;
            return Ok(Json(json!({"ok":true})));
        }
        _ => return Err(Failure(StatusCode::NOT_FOUND, "unknown_method")),
    };
    let action = if matches!(kind, SendKind::Message) {
        BotAction::Send
    } else {
        BotAction::Upload
    };
    let who = db
        .read(move |db| grant.sender.target(db, conversation, action))
        .await?;
    let id = send(db, who, req, kind).await?;
    Ok(sent(conversation, id))
}

fn sent(conversation: i64, id: i64) -> Json<Value> {
    Json(json!({"ok":true,"conversation":conversation,"message_id":id}))
}
