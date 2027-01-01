pub(crate) mod body;
pub(crate) mod bot_api;
pub(crate) mod bots;
pub(crate) mod keys;

use crate::{Context, Database, Error, RpcResult, attachments, messages, now};
use axum::{
    Json,
    extract::{Path, Request},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use body::Content;
use keys::Publisher;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::sync::Semaphore;

static REQUESTS: Semaphore = Semaphore::const_new(8);
static UPLOADS: Semaphore = Semaphore::const_new(2);
const BUSY: Failure = Failure(StatusCode::TOO_MANY_REQUESTS, "busy");
const UNAUTHORIZED: Failure = Failure(StatusCode::UNAUTHORIZED, "invalid_publish_key");
const CONFLICT: Error = Error::Rpc(-32009, "Idempotency conflict");
const LIMITED: Error = Error::Rpc(-32009, "Publish rate exceeded");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Failure(StatusCode, &'static str);

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"ok":false,"error":self.1}))).into_response()
    }
}

impl From<std::io::Error> for Failure {
    fn from(_: std::io::Error) -> Self {
        Self(StatusCode::INSUFFICIENT_STORAGE, "temporary_storage_failed")
    }
}
impl From<Error> for Failure {
    fn from(e: Error) -> Self {
        match e {
            CONFLICT => Self(StatusCode::CONFLICT, "idempotency_conflict"),
            LIMITED => BUSY,
            Error::Invalid | Error::Rpc(-32007, _) => {
                Self(StatusCode::BAD_REQUEST, "invalid_message")
            }
            Error::Rpc(-32020 | -32021 | -32015, _) => bot_api::FORBIDDEN,
            Error::Rpc(-32009 | -32006, _) => UNAUTHORIZED,
            _ => Self(StatusCode::SERVICE_UNAVAILABLE, "publish_failed"),
        }
    }
}

fn authorization(headers: &HeaderMap) -> Result<String, Failure> {
    if headers.get_all(header::AUTHORIZATION).iter().count() != 1 {
        return Err(UNAUTHORIZED);
    }
    let (scheme, token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.split_once(' '))
        .ok_or(UNAUTHORIZED)?;
    if !scheme.eq_ignore_ascii_case("bearer")
        || !token
            .strip_prefix("chat_pub_")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(UNAUTHORIZED);
    }
    Ok(hex::encode(Sha256::digest(token.as_bytes())))
}

#[derive(Clone)]
pub(crate) struct Publication {
    pub who: Publisher,
    pub client_id: i64,
    reply_to: Option<i64>,
    request_id: Option<String>,
    fingerprint: String,
}

impl Publication {
    fn check(&self, ctx: &Context<'_>) -> Result<Option<i64>, Error> {
        if let Some(request) = &self.request_id {
            let previous = ctx.db.query_row(
                "SELECT p.message_id,CASE WHEN m.conversation_id=? THEN p.fingerprint ELSE '' END
                 FROM channel_publications p JOIN messages m ON m.id=p.message_id WHERE p.key_id=? AND p.request_id=?",
                params![self.who.conversation, self.who.key, request],
                |r| Ok((r.get(0)?, r.get::<_, String>(1)?)),
            ).optional()?;
            if let Some((id, hash)) = previous {
                return if hash == self.fingerprint {
                    Ok(Some(id))
                } else {
                    Err(CONFLICT)
                };
            }
        }
        let limited = ctx.db.prepare_cached(
            "SELECT 1 FROM channel_publications WHERE key_id=? AND created_at>? LIMIT 1 OFFSET 59"
        )?.exists([self.who.key, now() - 60_000])?;
        if limited {
            return Err(LIMITED);
        }
        if let Some(id) = self.reply_to {
            let visible = ctx
                .db
                .prepare_cached(
                    "SELECT 1 FROM messages m JOIN conversation_members own
                 ON own.conversation_id=m.conversation_id AND own.user_id=?
                 WHERE m.id=? AND m.conversation_id=? AND m.id>own.visible_after AND NOT m.deleted",
                )?
                .exists([ctx.user, id, self.who.conversation])?;
            if !visible {
                return Err(Error::Invalid);
            }
        }
        Ok(None)
    }

    pub fn commit(
        &self,
        ctx: &mut Context<'_>,
        send: impl FnOnce(&mut Context<'_>) -> RpcResult,
    ) -> Result<i64, Error> {
        if let Some(id) = self.check(ctx)? {
            return Ok(id);
        }
        let id = send(ctx)?["id"].as_i64().ok_or(Error::Server)?;
        let time = now();
        ctx.db.execute(
            "INSERT INTO channel_publications(key_id,request_id,fingerprint,message_id,created_at)
             VALUES(?,?,?,?,?)",
            params![self.who.key, self.request_id, self.fingerprint, id, time],
        )?;
        ctx.db.execute(
            "UPDATE channel_publish_keys SET last_used_at=? WHERE id=?",
            [time, self.who.key],
        )?;
        Ok(id)
    }
}

pub(crate) async fn post(
    db: Database,
    Path(channel): Path<i64>,
    req: Request,
) -> Result<Json<Value>, Failure> {
    if req.headers().contains_key("x-chat-conversation") {
        return Err(Failure(StatusCode::BAD_REQUEST, "invalid_message"));
    }
    let digest = authorization(req.headers())?;
    let who = db
        .read(move |db| Publisher::lookup(db, channel, &digest))
        .await?;
    let id = send(db, who, req, SendKind::Channel).await?;
    Ok(Json(
        json!({"ok":true,"channel_id":channel,"message_id":id}),
    ))
}

fn idempotency_key(headers: &HeaderMap) -> Result<Option<&str>, Failure> {
    let invalid = Failure(StatusCode::BAD_REQUEST, "invalid_idempotency_key");
    let mut keys = headers.get_all("idempotency-key").iter();
    let Some(key) = keys.next() else {
        return Ok(None);
    };
    let id = key.to_str().map_err(|_| invalid)?;
    if keys.next().is_some()
        || id.is_empty()
        || id.len() > 128
        || !id.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(invalid);
    }
    Ok(Some(id))
}

enum SendKind {
    Channel,
    Message,
    Photo,
    Document,
}

async fn send(db: Database, who: Publisher, req: Request, kind: SendKind) -> Result<i64, Failure> {
    let conversation = who.conversation;
    let _slot = REQUESTS.try_acquire().map_err(|_| BUSY)?;
    let request_id = idempotency_key(req.headers())?.map(str::to_owned);
    let upload = body::mime(&req).eq_ignore_ascii_case("multipart/form-data");
    if !matches!(kind, SendKind::Channel)
        && upload != matches!(kind, SendKind::Photo | SendKind::Document)
    {
        return Err(body::UNSUPPORTED);
    }
    let file_slot = if upload {
        Some(UPLOADS.try_acquire().map_err(|_| BUSY)?)
    } else {
        None
    };
    let content = tokio::time::timeout(
        Duration::from_secs(if upload { 900 } else { 30 }),
        body::parse(req),
    )
    .await
    .map_err(|_| Failure(StatusCode::REQUEST_TIMEOUT, "timeout"))??;
    let fingerprint = content.fingerprint();
    let client_id = rand::random_range(1..=i64::MAX);
    let reply_to = match (kind, &content) {
        (SendKind::Message | SendKind::Channel, Content::Text(t)) => t.reply_to,
        (SendKind::Channel, Content::Attachment(a)) => a.reply_to,
        (SendKind::Photo, Content::Attachment(a)) if a.media_type.starts_with("image/") => {
            a.reply_to
        }
        (SendKind::Document, Content::Attachment(a))
            if a.media_type == "application/octet-stream" =>
        {
            a.reply_to
        }
        _ => return Err(body::UNSUPPORTED),
    };
    if reply_to.is_some_and(|id| id <= 0) {
        return Err(Error::Invalid.into());
    }
    let publish = Publication {
        who,
        client_id,
        reply_to,
        request_id,
        fingerprint,
    };
    let id = match content {
        Content::Text(t) => {
            let params = json!({
                "conversation": conversation, "client_id": client_id, "text": t.text,
                "reply_to": t.reply_to, "markdown": t.markdown
            });
            db.run(move |state| {
                state.publish_as(&publish.who, |ctx| {
                    publish.commit(ctx, |ctx| messages::handle(ctx, "send_message", &params))
                })
            })
            .await?
        }
        Content::Attachment(attachment) => {
            let check = publish.clone();
            let existing = db
                .run(move |state| state.publish_as(&check.who, |ctx| check.check(ctx)))
                .await?;
            if let Some(id) = existing {
                id
            } else {
                tokio::spawn(async move {
                    let _slot = file_slot;
                    attachments::inbound::upload(&db, publish, attachment).await
                })
                .await
                .map_err(|_| Error::Server)??
            }
        }
    };
    Ok(id)
}
