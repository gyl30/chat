use super::{DENIED, Id, access::random_token, groups};
use crate::{Context, Error, RpcResult, now};
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    conversation: Id,
    action: String,
    #[serde(default)]
    user: i64,
    #[serde(default)]
    token: String,
    #[serde(default)]
    seconds: i64,
    #[serde(default)]
    max_uses: i64,
    #[serde(default)]
    before: i64,
}

pub(super) fn audit(
    db: &Connection,
    group: i64,
    actor: i64,
    action: &str,
    target: i64,
) -> Result<(), Error> {
    db.execute("INSERT INTO group_audit(conversation_id,actor,action,target,created_at) VALUES(?,?,?,nullif(?,0),?)",
        params![group,actor,action,target,now()])?;
    Ok(())
}

fn issue(db: &Connection, group: i64, seconds: i64, max_uses: i64) -> Result<String, Error> {
    db.execute(
        "DELETE FROM group_invites WHERE conversation_id=? AND expires_at<=?",
        [group, now()],
    )?;
    if db.query_row(
        "SELECT count(*)>=50 FROM group_invites WHERE conversation_id=?",
        [group],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(DENIED);
    }
    let expires_at = now() + seconds * 1000;
    for _ in 0..5 {
        let code = random_token();
        if db.execute(
            "INSERT OR IGNORE INTO group_invites(token,conversation_id,expires_at,max_uses)
           SELECT ?1,?2,?3,?4 WHERE NOT EXISTS(SELECT 1 FROM conversations WHERE invite_token=?1)",
            params![code, group, expires_at, max_uses],
        )? > 0
        {
            return Ok(code);
        }
    }
    Err(Error::Server)
}

pub(super) fn handle(ctx: &mut Context<'_>, request: Request) -> RpcResult {
    let Request {
        conversation: Id(group),
        action,
        user,
        token,
        seconds,
        max_uses,
        before,
    } = request;
    groups::manager(ctx, group)?;
    let actor = ctx.user;
    let db = ctx.db;
    let mut issued = String::new();
    let changed = match (
        action.as_str(),
        user,
        token.as_str(),
        seconds,
        max_uses,
        before,
    ) {
        ("inspect", 0, "", 0, 0, 0..) => false,
        ("issue", 0, "", 1..=2592000, 1..=10000, 0) => {
            issued = issue(db, group, seconds, max_uses)?;
            true
        }
        ("revoke", 0, _, 0, 0, 0) if super::access::valid_token(&token) => {
            db.execute(
                "DELETE FROM group_invites WHERE conversation_id=? AND token=?",
                params![group, token],
            )? != 0
        }
        ("ban", 1.., "", 0, 0, 0) => {
            if db.execute("INSERT INTO group_bans(conversation_id,user_id)
             SELECT c.id,m.user_id FROM conversations c JOIN conversation_members m ON c.id=m.conversation_id
             WHERE c.id=? AND m.user_id=? AND m.user_id<>c.owner_id AND NOT m.is_admin",
             [group,user])?==0 {return Err(DENIED);}
            groups::remove_membership(db, group, user)?;
            ctx.notify_all(
                [user],
                "conversation",
                json!({"conversation":group,"removed":true}),
            );
            ctx.changed(group)?;
            true
        }
        ("unban", 1.., "", 0, 0, 0) => {
            db.execute(
                "DELETE FROM group_bans WHERE conversation_id=? AND user_id=?",
                [group, user],
            )? != 0
        }
        _ => return Err(Error::Invalid),
    };
    if changed {
        audit(db, group, actor, &action, user)?;
    }
    let invites=db.prepare_cached("SELECT token,expires_at,max_uses,uses FROM active_group_invites WHERE conversation_id=? ORDER BY expires_at, token")?
        .query_map([group],|r| Ok(json!({"token":r.get::<_,String>(0)?,"expires_at":r.get::<_,i64>(1)?,"max_uses":r.get::<_,i64>(2)?,"uses":r.get::<_,i64>(3)?})))?
        .collect::<Result<Vec<_>,_>>()?;
    let mut bans=db.prepare_cached("SELECT user_id,username FROM group_bans JOIN users ON id=user_id WHERE conversation_id=?1 AND (?2=0 OR user_id<?2) ORDER BY user_id DESC LIMIT 51")?
        .query_map([group,before],|r|Ok(json!({"user":r.get::<_,i64>(0)?,"username":r.get::<_,String>(1)?})))?
        .collect::<Result<Vec<_>,_>>()?;
    let next = if bans.len() > 50 {
        bans.pop();
        bans[49]["user"].as_i64()
    } else {
        None
    };
    let events=db.prepare_cached("SELECT actor,action,coalesce(target,0),created_at FROM group_audit WHERE conversation_id=? ORDER BY id DESC LIMIT 50")?
        .query_map([group],|r|Ok(json!({"actor":r.get::<_,i64>(0)?,"action":r.get::<_,String>(1)?,"target":r.get::<_,i64>(2)?,"created_at":r.get::<_,i64>(3)?})))?
        .collect::<Result<Vec<_>,_>>()?;
    Ok(
        json!({"issued":issued,"changed":changed,"invites":invites,"bans":bans,"next":next,"events":events}),
    )
}
