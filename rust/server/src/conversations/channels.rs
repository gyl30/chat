use super::{Id, groups, valid_title};
use crate::{Context, Error, RpcResult, View, now};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

const DENIED: Error = Error::Rpc(-32009, "Channel permission denied");
const UNAVAILABLE: Error = Error::Rpc(-32006, "Channel unavailable");

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Create { title: String },
    Subscribe { conversation: Id },
    Unsubscribe { conversation: Id },
    Delete { conversation: Id },
}

pub(crate) fn handle(ctx: &mut Context<'_>, method: &str, params: &Value) -> RpcResult {
    use Command::*;
    let action = method.strip_suffix("_channel").ok_or(Error::NotFound)?;
    let command: Command = serde_json::from_value(json!({(action):params}))?;
    match command {
        Create { title } if valid_title(&title) => create(ctx, title),
        Subscribe {
            conversation: Id(id),
        } => subscribe(ctx, id),
        Unsubscribe {
            conversation: Id(id),
        } => unsubscribe(ctx, id),
        Delete {
            conversation: Id(id),
        } => delete(ctx, id),
        _ => Err(Error::Invalid),
    }
}

fn create(ctx: &mut Context<'_>, title: String) -> RpcResult {
    ctx.db.execute(
        "INSERT INTO conversations(kind,title,owner_id,activity) VALUES('channel',?,?,?)",
        params![title, ctx.user, now()],
    )?;
    let id = ctx.db.last_insert_rowid();
    ctx.db.execute(
        "INSERT INTO conversation_members(conversation_id,user_id) VALUES(?,?)",
        [id, ctx.user],
    )?;
    ctx.changed(id)?;
    Ok(json!({"conversation":id}))
}

pub(crate) fn list(ctx: &View<'_>, _: &str, params: &Value) -> RpcResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct List {
        #[serde(default)]
        query: String,
        before: Option<Id>,
    }
    let List { query, before } = List::deserialize(params)?;
    if query.len() > 256 || query.contains('\0') {
        return Err(Error::Invalid);
    }
    let before = before.map_or(0, |id| id.0);
    let mut stmt = ctx
        .db
        .prepare_cached(include_str!("../../../../common/sql/list_channels.sql"))?;
    let mut channels = stmt
        .query_map(params![ctx.user, query, before], |row| {
            Ok(json!({
                "conversation": row.get::<_, i64>(0)?,
                "title": row.get::<_, String>(1)?,
                "owner": row.get::<_, i64>(2)?,
                "subscriber_count": row.get::<_, i64>(3)?,
                "subscribed": row.get::<_, bool>(4)?,
                "owner_username": row.get::<_, String>(5)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next = if channels.len() > 20 {
        channels.pop();
        channels[19]["conversation"].clone()
    } else {
        json!(0)
    };
    Ok(json!({"channels":channels,"next":next}))
}

fn owner(ctx: &View<'_>, id: i64) -> Result<Option<i64>, Error> {
    Ok(ctx.db.prepare_cached(
        "SELECT owner_id FROM conversations WHERE id=? AND kind='channel' AND owner_id IS NOT NULL",
    )?.query_row([id], |row| row.get(0)).optional()?)
}

fn subscribe(ctx: &mut Context<'_>, id: i64) -> RpcResult {
    owner(ctx, id)?.ok_or(UNAVAILABLE)?;
    let changed = ctx.db.execute(
        "INSERT INTO conversation_members(conversation_id,user_id,last_read_message_id)
         VALUES(?1,?2,coalesce((SELECT max(id) FROM messages WHERE conversation_id=?1),0))
         ON CONFLICT(conversation_id,user_id) DO NOTHING",
        [id, ctx.user],
    )? != 0;
    if changed {
        ctx.changed(id)?;
    }
    Ok(json!({"changed":changed}))
}

fn unsubscribe(ctx: &mut Context<'_>, id: i64) -> RpcResult {
    if owner(ctx, id)?.ok_or(UNAVAILABLE)? == ctx.user {
        return Err(DENIED);
    }
    let changed = ctx.db.execute(
        "DELETE FROM conversation_members WHERE conversation_id=? AND user_id=?",
        [id, ctx.user],
    )? != 0;
    if changed {
        ctx.notify_all(
            [ctx.user],
            "conversation",
            json!({"conversation":id,"removed":true}),
        );
        ctx.changed(id)?;
    }
    Ok(json!({"changed":changed}))
}

fn delete(ctx: &mut Context<'_>, id: i64) -> RpcResult {
    match owner(ctx, id)? {
        Some(owner) if owner == ctx.user => groups::erase_and_notify(ctx, id),
        Some(_) => Err(DENIED),
        None if ctx
            .db
            .prepare_cached(
                "SELECT 1 FROM dissolved_groups WHERE conversation_id=? AND owner_id=?",
            )?
            .exists([id, ctx.user])? =>
        {
            Ok(json!({"changed":false}))
        }
        None => Err(UNAVAILABLE),
    }
}
