mod bundles;
mod history;
mod polls;
mod write;

pub(crate) use write::attachment;

use crate::{Context, Error, RpcResult, View, session::event};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::Deserialize;
use serde_json::{Value, json};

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

fn voice(row: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(match row.get::<_, Option<i64>>("duration_ms")? {
        Some(ms) => json!({"duration_ms":ms,"waveform":row.get::<_,String>("waveform")?}),
        None => Value::Null,
    })
}

fn payload(row: &Row<'_>) -> rusqlite::Result<Value> {
    let int = |key: &str| row.get::<_, i64>(key);
    let text = |key: &str| row.get::<_, String>(key);
    let flag = |key: &str| row.get::<_, bool>(key);
    let reply = match row.get::<_, Option<i64>>("quoted_id")? {
        Some(id) => {
            json!({"id":id, "from":int("quoted_sender")?, "username":text("quoted_username")?,
            "nickname":text("quoted_nickname")?, "text":text("quoted_body")?, "deleted":flag("quoted_deleted")?,
            "edited_at":row.get::<_,Option<i64>>("quoted_edited")?})
        }
        None => Value::Null,
    };
    let attachment = match row.get::<_, Option<String>>("object_key")? {
        Some(key) => {
            json!({"filename":text("filename")?, "size":int("size")?, "media_type":text("media_type")?,
            "object_key":key,"voice":voice(row)?})
        }
        None => Value::Null,
    };
    Ok(json!({
        "nickname":text("nickname")?, "username":text("username")?, "avatar_revision":int("avatar_revision")?,
        "has_avatar":flag("has_avatar")?, "forwarded_user":int("forwarded_user")?, "forwarded_from":text("forwarded_from")?,
        "id":int("id")?, "conversation":int("conversation_id")?, "from":int("sender_id")?, "timestamp":int("created_at")?,
        "text":text("body")?, "reply":reply, "edited_at":row.get::<_,Option<i64>>("edited_at")?, "deleted":flag("deleted")?,
        "content":text("content")?, "poll":null, "markdown":flag("markdown")?, "mention_all":flag("mention_all")?,
        "attachment":attachment, "caption":row.get::<_,Option<String>>("caption")?,
        "reaction_revision":int("reaction_revision")?, "client_id":row.get::<_,Option<i64>>("client_id")?
    }))
}

pub(crate) fn message(db: &Connection, user: i64, id: i64) -> RpcResult {
    let mut msg = db
        .prepare_cached(
            "SELECT m.id,m.conversation_id,m.sender_id,m.created_at,m.body,m.content,m.markdown,
            m.deleted,m.edited_at,m.reaction_revision,m.mention_all AND NOT m.deleted AS mention_all,
            CASE WHEN m.sender_id=?1 THEN m.client_id END AS client_id,
            u.username,u.nickname,u.avatar_revision,EXISTS(SELECT 1 FROM user_avatars WHERE user_id=u.id) AS has_avatar,
            coalesce(origin.id,0) AS forwarded_user,coalesce(nullif(origin.nickname,''),origin.username,'') AS forwarded_from,
            r.id AS quoted_id,r.sender_id AS quoted_sender,r.edited_at AS quoted_edited,r.deleted AS quoted_deleted,
            substr(r.body,1,160) AS quoted_body,author.username AS quoted_username,author.nickname AS quoted_nickname,
            a.object_key,a.filename,a.media_type,a.size,a.duration_ms,lower(hex(a.waveform)) AS waveform,m.caption
         FROM readable_messages m JOIN users u ON u.id=m.sender_id
         JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1 AND m.id>own.visible_after
         LEFT JOIN users origin ON origin.id=m.original_sender AND NOT m.deleted
         LEFT JOIN readable_messages r ON r.id=m.reply_to_id AND r.conversation_id=m.conversation_id AND r.id>own.visible_after
         LEFT JOIN users author ON author.id=r.sender_id
         LEFT JOIN message_attachments ref ON ref.message_id=m.id AND NOT m.deleted
         LEFT JOIN files a ON a.object_key=ref.object_key WHERE m.id=?2",
        )?
        .query_row([user, id], payload)
        .optional()?
        .ok_or(UNAVAILABLE)?;

    let mentions = db
        .prepare_cached(
            "SELECT u.id,u.username FROM message_mentions mm JOIN users u ON u.id=mm.user_id
        WHERE mm.message_id=? ORDER BY u.id",
        )?
        .query_map([id], |r| {
            Ok(json!({"user":r.get::<_,i64>(0)?,"username":r.get::<_,String>(1)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    msg["mentions"] = Value::Array(mentions);
    msg["reactions"] = reactions(db, id)?;
    if msg["content"] == "poll" && msg["deleted"] == false {
        msg["poll"] = polls::summary(db, id, user)?;
    }
    Ok(msg)
}

fn reactions(db: &Connection, id: i64) -> RpcResult {
    let mut statement = db.prepare_cached(
        "SELECT emoji,user_id FROM message_reactions WHERE message_id=? ORDER BY emoji,user_id",
    )?;
    let mut rows = statement.query([id])?;
    let mut groups = std::collections::BTreeMap::<String, Vec<i64>>::new();
    while let Some(row) = rows.next()? {
        groups.entry(row.get(0)?).or_default().push(row.get(1)?);
    }
    Ok(Value::Array(
        groups
            .into_iter()
            .map(|(emoji, users)| json!({"emoji":emoji,"users":users}))
            .collect(),
    ))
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
