use crate::{Context, Error, RpcResult, View, now};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const DELETED: Error = Error::Rpc(-32022, "Account deleted");
const MISSING: Error = Error::Rpc(-32006, "Contact or group unavailable");

pub fn user(db: &Connection, id: i64) -> RpcResult {
    db.prepare_cached("SELECT username,nickname,avatar_revision,EXISTS(SELECT 1 FROM user_avatars WHERE user_id=?1) FROM users WHERE id=?1")?
        .query_row([id],|r|Ok(json!({"id":id,"username":r.get::<_,String>(0)?,"nickname":r.get::<_,String>(1)?,
            "avatar_revision":r.get::<_,i64>(2)?,"has_avatar":r.get::<_,bool>(3)?})))
        .optional()?.ok_or(Error::Rpc(-32005,"User not found"))
}

pub fn audience(db: &Connection, id: i64) -> Result<BTreeSet<i64>, Error> {
    Ok(db.prepare_cached("SELECT ?1 UNION SELECT contact_id FROM contacts WHERE owner_id=?1
        UNION SELECT m.user_id FROM conversation_members own JOIN conversations c ON c.id=own.conversation_id AND c.kind='group'
        JOIN conversation_members m ON m.conversation_id=c.id WHERE own.user_id=?1")?
        .query_map([id],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum ContactQuery {
    GetContacts {},
    GetFriendRequests {},
    ListBlockedUsers {},
    GetUserProfile { user: i64 },
    SearchUsers { query: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum ContactCommand {
    GetPresence {},
    SetUserProfile { nickname: String, signature: String },
    BlockUser { user: i64 },
    UnblockUser { user: i64 },
    SendFriendRequest { user: i64 },
    RespondFriendRequest { user: i64, accept: bool },
    RemoveContact { user: i64 },
    SetFriendRemark { user: i64, remark: String },
    MoveFriend { user: i64, group: String },
    CreateFriendGroup { name: String },
    RenameFriendGroup { group: String, name: String },
    DeleteFriendGroup { group: String },
}

fn label(text: &str) -> bool {
    text.chars().count() <= 32 && !text.contains('\0') && !text.contains(chat_protocol::directional)
}

fn group_name(name: &str) -> bool {
    label(name) && !name.trim().is_empty() && name != "我的好友"
}

pub fn read(ctx: &View<'_>, method: &str, p: &Value) -> RpcResult {
    use ContactQuery::*;
    match serde_json::from_value(json!({(method):p}))? {
        GetContacts {} => list(ctx),
        GetFriendRequests {} => requests(ctx),
        GetUserProfile { user } if user > 0 => profile(ctx, user),
        SearchUsers { query } if !query.is_empty() => users(ctx, Some(query)),
        ListBlockedUsers {} => users(ctx, None),
        _ => Err(Error::Invalid),
    }
}

fn profile(ctx: &View<'_>, id: i64) -> RpcResult {
    let can_view = audience(ctx.db, ctx.user)?.contains(&id);
    ctx.db.query_row("SELECT username,nickname,CASE WHEN ? THEN signature ELSE '' END FROM users WHERE id=?2
        AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?2 AND owner_id<>?3)",
        params![can_view,id,ctx.user],|r|Ok(json!({"id":id,"username":r.get::<_,String>(0)?,"nickname":r.get::<_,String>(1)?,"signature":r.get::<_,String>(2)?})))
        .optional()?.ok_or(Error::Rpc(-32006,"User unavailable"))
}

pub fn handle(ctx: &mut Context<'_>, method: &str, p: &Value) -> RpcResult {
    use ContactCommand::*;
    let db = ctx.db;
    let u = ctx.user;
    let request: ContactCommand = serde_json::from_value(json!({(method):p}))?;
    let change = match request {
        GetPresence {} => {
            let rows = db
                .prepare_cached(
                    "SELECT contact_id FROM contacts WHERE owner_id=? ORDER BY contact_id",
                )?
                .query_map([u], |r| {
                    let id: i64 = r.get(0)?;
                    Ok(json!({"user":id,"online":ctx.online(id)}))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(json!({"users":rows}));
        }
        SetUserProfile {
            nickname,
            signature,
        } if label(&nickname) && signature.chars().count() <= 128 && !signature.contains('\0') => {
            db.execute(
                "UPDATE users SET nickname=?,signature=? WHERE id=?",
                params![nickname, signature, u],
            )?;
            ctx.notify_all(audience(db, u)?, "profile_changed", json!({"user":u}));
            return Ok(json!({"changed":true}));
        }
        BlockUser { user } | UnblockUser { user } if user > 0 && user != u => {
            return block(ctx, user, method == "block_user");
        }
        SendFriendRequest { user } => return friendship(ctx, user, Action::Request),
        RespondFriendRequest { user, accept } => {
            return friendship(ctx, user, Action::Respond(accept));
        }
        RemoveContact { user } => return friendship(ctx, user, Action::Remove),
        SetFriendRemark { user, remark } if user > 0 && label(&remark) => db.execute(
            "UPDATE contacts SET remark=? WHERE owner_id=? AND contact_id=?",
            params![remark, u, user],
        ),
        MoveFriend { user, group } if user > 0 => db.execute(
            "UPDATE contacts SET friend_group=nullif(?,'') WHERE owner_id=? AND contact_id=?",
            params![group, u, user],
        ),
        CreateFriendGroup { name } if group_name(&name) => db.execute(
            "INSERT INTO friend_groups(owner_id,name) VALUES(?,?)",
            params![u, name],
        ),
        RenameFriendGroup { group, name } if !group.is_empty() && group_name(&name) => db.execute(
            "UPDATE friend_groups SET name=? WHERE owner_id=? AND name=?",
            params![name, u, group],
        ),
        DeleteFriendGroup { group } if !group.is_empty() => db.execute(
            "DELETE FROM friend_groups WHERE owner_id=? AND name=?",
            params![u, group],
        ),
        _ => return Err(Error::Invalid),
    };
    match change {
        Ok(0) => return Err(MISSING),
        Err(err) if err.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) => {
            return Err(MISSING);
        }
        Err(err) => return Err(err.into()),
        Ok(_) => {}
    }
    ctx.notify_all([u], "contacts_changed", Value::Null);
    Ok(json!({"changed":true}))
}

fn list(ctx: &View<'_>) -> RpcResult {
    let groups = ctx
        .db
        .prepare_cached(
            "SELECT name FROM friend_groups WHERE owner_id=? ORDER BY name COLLATE chat_natural",
        )?
        .query_map([ctx.user], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let users=ctx.db.prepare_cached("SELECT u.id,u.username,u.nickname,u.avatar_revision,a.user_id IS NOT NULL,c.remark,coalesce(c.friend_group,'')
        FROM contacts c JOIN users u ON u.id=c.contact_id LEFT JOIN user_avatars a ON a.user_id=u.id
        WHERE c.owner_id=? ORDER BY u.username COLLATE chat_natural,u.id")?
        .query_map([ctx.user],|r|Ok(json!({"id":r.get::<_,i64>(0)?,"username":r.get::<_,String>(1)?,"nickname":r.get::<_,String>(2)?,
            "avatar_revision":r.get::<_,i64>(3)?,"has_avatar":r.get::<_,bool>(4)?,"remark":r.get::<_,String>(5)?,"group":r.get::<_,String>(6)?})))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"users":users,"groups":groups}))
}

fn users(ctx: &View<'_>, query: Option<String>) -> RpcResult {
    let (sql, args) = if query.is_some() {
        ("SELECT id FROM users WHERE id<>?1 AND deleted_at IS NULL
         AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=users.id) AND (instr(chat_lower(username),chat_lower(?2))=1
         OR instr(chat_lower(nickname),chat_lower(?2))>0) ORDER BY (username=?2) DESC,username COLLATE chat_natural,id LIMIT 20", params![ctx.user, query])
    } else {
        (
            "SELECT blocked_id FROM user_blocks WHERE owner_id=? ORDER BY created_at DESC,blocked_id DESC",
            params![ctx.user],
        )
    };
    let users = ctx
        .db
        .prepare_cached(sql)?
        .query_map(args, |r| r.get::<_, i64>(0))?
        .map(|id| user(ctx.db, id?))
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(json!({"users":users}))
}

fn requests(ctx: &View<'_>) -> RpcResult {
    let (mut incoming, mut outgoing) = (vec![], vec![]);
    let mut stmt=ctx.db.prepare_cached("SELECT requester_id,recipient_id,created_at FROM friend_requests WHERE requester_id=?1 OR recipient_id=?1
        ORDER BY created_at DESC, max(requester_id,recipient_id) DESC,min(requester_id,recipient_id) DESC")?;
    let mut rows = stmt.query([ctx.user])?;
    while let Some(row) = rows.next()? {
        let (from, to, created): (i64, i64, i64) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let (id, list) = if from == ctx.user {
            (to, &mut outgoing)
        } else {
            (from, &mut incoming)
        };
        list.push(json!({"user":user(ctx.db,id)?,"created_at":created}));
    }
    Ok(json!({"incoming":incoming,"outgoing":outgoing}))
}

fn notify_pair(ctx: &mut Context<'_>, peer: i64) {
    ctx.notify_all([ctx.user, peer], "friendship", Value::Null);
}

fn block(ctx: &mut Context<'_>, peer: i64, blocked: bool) -> RpcResult {
    if ctx
        .db
        .prepare_cached("SELECT 1 FROM bots WHERE user_id=? AND owner_id<>?")?
        .exists([peer, ctx.user])?
    {
        return Err(MISSING);
    }
    let target = user(ctx.db, peer)?;
    let pair = [ctx.user, peer];
    let changed = if blocked {
        if ctx
            .db
            .prepare_cached("SELECT 1 FROM users WHERE id=? AND deleted_at IS NOT NULL")?
            .exists([peer])?
        {
            return Err(DELETED);
        }
        ctx.db.execute("INSERT INTO user_blocks(owner_id,blocked_id,created_at) VALUES(?,?,?) ON CONFLICT DO NOTHING",[ctx.user,peer,now()])?
    } else {
        ctx.db.execute(
            "DELETE FROM user_blocks WHERE owner_id=? AND blocked_id=?",
            pair,
        )?
    } != 0;
    if changed {
        ctx.notify_all(
            [ctx.user],
            "blocks_changed",
            json!({"user":target,"blocked":blocked}),
        );
    }
    if blocked
        && ctx.db.execute(
            "DELETE FROM friend_requests WHERE (requester_id=?1 AND recipient_id=?2)
                OR (requester_id=?2 AND recipient_id=?1)",
            pair,
        )? != 0
    {
        notify_pair(ctx, peer);
    }
    Ok(json!({"changed":changed}))
}

enum Action {
    Request,
    Respond(bool),
    Remove,
}

fn friendship(ctx: &mut Context<'_>, peer: i64, action: Action) -> RpcResult {
    let u = ctx.user;
    if peer <= 0 || peer == u {
        return Err(Error::Invalid);
    }
    let db = ctx.db;
    let pair = [u, peer];
    let deleted = db
        .query_row(
            "SELECT deleted_at IS NOT NULL FROM users WHERE id=?1
             AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?1)",
            [peer],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .ok_or(Error::Rpc(-32004, "User not found"))?;
    if matches!(action, Action::Remove) {
        let removed=db.execute("DELETE FROM contacts WHERE (owner_id=?1 AND contact_id=?2) OR (owner_id=?2 AND contact_id=?1)",pair)?>0;
        if removed {
            notify_pair(ctx, peer);
        }
        return Ok(json!({"removed":removed}));
    }
    if deleted {
        return Err(DELETED);
    }
    let state = match action {
        Action::Request => {
            if db
                .prepare_cached("SELECT 1 FROM contacts WHERE owner_id=? AND contact_id=?")?
                .exists(pair)?
            {
                return Err(Error::Rpc(-32004, "Already friends"));
            }
            let mut blocks =
                db.prepare_cached("SELECT 1 FROM user_blocks WHERE owner_id=? AND blocked_id=?")?;
            if blocks.exists(pair)? {
                return Err(Error::Rpc(-32021, "Peer blocked"));
            }
            if blocks.exists([peer, u])? {
                return Err(Error::Rpc(-32020, "Blocked by peer"));
            }
            if db.execute("INSERT INTO friend_requests(requester_id,recipient_id,created_at) VALUES(?,?,?) ON CONFLICT DO NOTHING",[u,peer,now()])?>0 {
                notify_pair(ctx,peer);
            }else if db.prepare_cached("SELECT 1 FROM friend_requests WHERE requester_id=? AND recipient_id=?")?.exists([peer,u])?{
                return Ok(json!({"user":user(db,peer)?,"state":"incoming_pending"}));
            }
            "outgoing_pending"
        }
        Action::Respond(accept) => {
            if db.execute(
                "DELETE FROM friend_requests WHERE requester_id=? AND recipient_id=?",
                [peer, u],
            )? == 0
            {
                return Err(Error::Rpc(-32004, "Incoming friend request not found"));
            }
            notify_pair(ctx, peer);
            if accept {
                db.execute("INSERT INTO contacts(owner_id,contact_id,created_at) VALUES(?1,?2,?3),(?2,?1,?3)",[u,peer,now()])?;
                "accepted"
            } else {
                "none"
            }
        }
        Action::Remove => unreachable!(),
    };
    Ok(json!({"user":user(db,peer)?,"state":state}))
}
