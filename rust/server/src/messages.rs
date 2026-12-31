mod bundles;
mod history;
mod polls;
mod write;

pub(crate) use write::{attachment, change};

use crate::{Context, Error, RpcResult, View, session::event};
use rusqlite::{Connection, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const UNAVAILABLE: Error = Error::Rpc(-32007, "Message unavailable");
const NO_CONVERSATION: Error = Error::Rpc(-32006, "Conversation unavailable");

pub(crate) fn read(ctx: &View<'_>, method: &str, p: &Value) -> RpcResult {
    match method {
        "get_messages" | "search_messages" => history::page(ctx, p, method == "search_messages"),
        "message_search_scopes" => history::scopes(ctx),
        "search_all_messages" => history::search(ctx, p),
        "list_message_bookmarks" => history::bookmarks(ctx, p),
        "get_message_bookmark" => history::bookmark(ctx, p),
        "get_forwarded_messages" => bundles::page(ctx, p),
        "get_poll" | "get_poll_voters" => polls::read(ctx, method, p),
        _ => Err(Error::NotFound),
    }
}

pub(crate) fn handle(ctx: &mut Context<'_>, method: &str, p: &Value) -> RpcResult {
    match method {
        "send_message" => write::send(ctx, p),
        "edit_message" | "delete_message" => write::update(ctx, p, method == "delete_message"),
        "set_message_reaction" => write::react(ctx, p),
        "set_message_bookmark" => history::set_bookmark(ctx, p),
        "vote_poll" | "close_poll" => polls::change(ctx, method, p),
        _ => Err(Error::NotFound),
    }
}

fn parse<'a, T: Deserialize<'a>>(params: &'a Value) -> Result<T, Error> {
    if !params.is_object() {
        return Err(Error::Invalid);
    }
    Ok(T::deserialize(params)?)
}

/// 时长所在的列之后是波形。
fn voice(row: &Row<'_>, duration: usize) -> rusqlite::Result<Value> {
    Ok(match row.get::<_, Option<i64>>(duration)? {
        Some(ms) => json!({"duration_ms":ms,"waveform":row.get::<_,String>(duration + 1)?}),
        None => Value::Null,
    })
}

fn payload(row: &Row<'_>) -> rusqlite::Result<(i64, Value)> {
    let int = |column: usize| row.get::<_, i64>(column);
    let text = |column: usize| row.get::<_, String>(column);
    let flag = |column: usize| row.get::<_, bool>(column);
    let maybe = |column: usize| row.get::<_, Option<i64>>(column);
    let reply = match maybe(18)? {
        Some(id) => json!({"id":id, "from":int(19)?, "edited_at":maybe(20)?, "deleted":flag(21)?,
            "text":text(22)?, "username":text(23)?, "nickname":text(24)?}),
        None => Value::Null,
    };
    let attachment = match row.get::<_, Option<String>>(25)? {
        Some(key) => {
            json!({"object_key":key, "filename":text(26)?, "media_type":text(27)?, "size":int(28)?,
            "voice":voice(row, 29)?})
        }
        None => Value::Null,
    };
    let id = int(0)?;
    Ok((
        id,
        json!({
            "id":id, "conversation":int(1)?, "from":int(2)?, "timestamp":int(3)?, "text":text(4)?,
            "content":text(5)?, "markdown":flag(6)?, "deleted":flag(7)?, "edited_at":maybe(8)?,
            "reaction_revision":int(9)?, "mention_all":flag(10)?, "client_id":maybe(11)?,
            "username":text(12)?, "nickname":text(13)?, "avatar_revision":int(14)?, "has_avatar":flag(15)?,
            "forwarded_user":int(16)?, "forwarded_from":text(17)?, "reply":reply, "attachment":attachment,
            "caption":row.get::<_,Option<String>>(31)?, "revision":int(32)?, "poll":null, "mentions":[], "reactions":[]
        }),
    ))
}

pub(crate) fn message(db: &Connection, user: i64, id: i64) -> RpcResult {
    messages(db, user, &[id])?.pop().ok_or(UNAVAILABLE)
}

/// 按编号升序返回其中对该用户可见的消息。
fn messages(db: &Connection, user: i64, ids: &[i64]) -> Result<Vec<Value>, Error> {
    let page = serde_json::to_string(ids)?;
    let mut messages = db
        .prepare_cached(
            "SELECT m.id,m.conversation_id,m.sender_id,m.created_at,m.body,m.content,m.markdown,
            m.deleted,m.edited_at,m.reaction_revision,m.mention_all AND NOT m.deleted,
            CASE WHEN m.sender_id=?1 THEN m.client_id END,
            u.username,u.nickname,u.avatar_revision,EXISTS(SELECT 1 FROM user_avatars WHERE user_id=u.id),
            coalesce(origin.id,0),coalesce(nullif(origin.nickname,''),origin.username,''),
            r.id,r.sender_id,r.edited_at,r.deleted,substr(r.body,1,160),author.username,author.nickname,
            a.object_key,a.filename,a.media_type,a.size,a.duration_ms,lower(hex(a.waveform)),m.caption,m.revision
         FROM json_each(?2) page CROSS JOIN readable_messages m ON m.id=page.value JOIN users u ON u.id=m.sender_id
         JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1 AND m.id>own.visible_after
         LEFT JOIN users origin ON origin.id=m.original_sender AND NOT m.deleted
         LEFT JOIN readable_messages r ON r.id=m.reply_to_id AND r.conversation_id=m.conversation_id AND r.id>own.visible_after
         LEFT JOIN users author ON author.id=r.sender_id
         LEFT JOIN message_attachments ref ON ref.message_id=m.id AND NOT m.deleted
         LEFT JOIN files a ON a.object_key=ref.object_key",
        )?
        .query_map(params![user, page], payload)?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    let mut statement = db.prepare_cached(
        "SELECT mention.message_id,u.id,u.username
         FROM json_each(?) page CROSS JOIN message_mentions mention ON mention.message_id=page.value
         JOIN users u ON u.id=mention.user_id ORDER BY u.id",
    )?;
    let mut rows = statement.query([&page])?;
    while let Some(row) = rows.next()? {
        if let Some(msg) = messages.get_mut(&row.get(0)?)
            && let Some(mentions) = msg["mentions"].as_array_mut()
        {
            mentions.push(json!({"user":row.get::<_,i64>(1)?,"username":row.get::<_,String>(2)?}));
        }
    }
    for (id, list) in reactions(db, &page)? {
        if let Some(msg) = messages.get_mut(&id) {
            msg["reactions"] = list;
        }
    }
    for (&id, msg) in &mut messages {
        if msg["content"] == "poll" && msg["deleted"] == false {
            msg["poll"] = polls::summary(db, id, user)?;
        }
    }
    Ok(messages.into_values().collect())
}

/// 参数是消息编号的 JSON 数组，结果只含有回应的消息。
fn reactions(db: &Connection, page: &str) -> Result<BTreeMap<i64, Value>, Error> {
    let mut statement = db.prepare_cached(
        "SELECT r.message_id,r.emoji,r.user_id
         FROM json_each(?) page CROSS JOIN message_reactions r ON r.message_id=page.value ORDER BY r.user_id",
    )?;
    let mut rows = statement.query([page])?;
    let mut messages = BTreeMap::<i64, BTreeMap<String, Vec<i64>>>::new();
    while let Some(row) = rows.next()? {
        let emojis = messages.entry(row.get(0)?).or_default();
        emojis.entry(row.get(1)?).or_default().push(row.get(2)?);
    }
    Ok(messages
        .into_iter()
        .map(|(id, emojis)| {
            let list = emojis
                .into_iter()
                .map(|(emoji, users)| json!({"emoji":emoji,"users":users}))
                .collect();
            (id, Value::Array(list))
        })
        .collect())
}

fn audience(ctx: &Context<'_>, conversation: i64, id: i64) -> Result<Vec<(i64, i64)>, Error> {
    let users = ctx
        .db
        .prepare_cached(
            "SELECT user_id,visible_after FROM conversation_members
        WHERE conversation_id=? AND visible_after<?",
        )?
        .query_map([conversation, id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(users
        .into_iter()
        .filter(|&(user, _)| ctx.online(user))
        .collect())
}

fn publish(
    ctx: &mut Context<'_>,
    method: &str,
    conversation: i64,
    id: i64,
    mut msg: Value,
) -> Result<(), Error> {
    msg["client_id"] = Value::Null;
    let quote = msg["reply"]["id"].as_i64();
    let full = event(method, msg.clone());
    if full.len() > 65536 {
        return Err(Error::Invalid);
    }
    msg["reply"] = Value::Null;
    let mut unquoted = None;
    for (recipient, after) in audience(ctx, conversation, id)? {
        let text = if quote.is_some_and(|q| q <= after) {
            unquoted.get_or_insert_with(|| event(method, msg.clone()))
        } else {
            &full
        };
        ctx.send(recipient, false, text.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
