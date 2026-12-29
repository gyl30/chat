use super::groups::{consume_request, join as add_member, manager};
use crate::{Context, Error, RpcResult, View, now, session::Memory};
use rand::Rng;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
const WINDOW: Duration = Duration::from_secs(10 * 60);
const MAX_FAILURES: u8 = 10;

#[derive(Default)]
pub(crate) struct InviteAttempts(HashMap<i64, (Instant, u8)>);

impl InviteAttempts {
    fn check(&mut self, user: i64) -> Result<(), Error> {
        if let Some((start, count)) = self.0.get(&user) {
            if start.elapsed() >= WINDOW {
                self.0.remove(&user);
            } else if *count >= MAX_FAILURES {
                return Err(Error::Rpc(-32019, "Too many invite attempts"));
            }
        }
        Ok(())
    }

    fn failed(&mut self, user: i64) {
        if self.0.len() >= 1024 {
            self.0.retain(|_, (start, _)| start.elapsed() < WINDOW);
        }
        self.0.entry(user).or_insert_with(|| (Instant::now(), 0)).1 += 1;
    }
}

fn token(ctx: &View<'_>, group: i64) -> Result<Option<String>, Error> {
    manager(ctx, group)?;
    Ok(ctx.db.query_row(
        "SELECT invite_token FROM conversations WHERE id=?",
        [group],
        |r| r.get(0),
    )?)
}

pub(super) fn invite(ctx: &View<'_>, group: i64) -> RpcResult {
    Ok(json!({"token":token(ctx, group)?}))
}

pub(super) fn create_invite(ctx: &mut Context<'_>, group: i64) -> RpcResult {
    if let Some(token) = token(ctx, group)? {
        return Ok(json!({"token":token}));
    }
    let mut rng = rand::rng();
    for _ in 0..5 {
        let code: String = (0..8)
            .map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char)
            .collect();
        if ctx.db.execute(
            "UPDATE OR IGNORE conversations SET invite_token=? WHERE id=?",
            params![code, group],
        )? > 0
        {
            ctx.changed(group)?;
            return Ok(json!({"token":code}));
        }
    }
    Err(Error::Server)
}

pub(super) fn revoke_invite(ctx: &mut Context<'_>, group: i64) -> RpcResult {
    if token(ctx, group)?.is_some() {
        ctx.db.execute(
            "UPDATE conversations SET invite_token=NULL WHERE id=?",
            [group],
        )?;
        ctx.changed(group)?;
    }
    Ok(json!({"token":null}))
}

fn publish(ctx: &mut Context<'_>, group: i64, user: i64, state: &str) -> Result<(), Error> {
    let recipients = ctx
        .db
        .prepare_cached(
            "SELECT m.user_id FROM conversation_members m JOIN conversations c ON c.id=m.conversation_id
         WHERE c.id=? AND (m.is_admin OR m.user_id=c.owner_id) UNION SELECT ?",
        )?
        .query_map([group, user], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ctx.notify_all(
        recipients,
        "join_request",
        json!({"conversation":group,"user":user,"state":state}),
    );
    Ok(())
}

pub(crate) fn join(
    ctx: &mut Context<'_>,
    memory: &mut Memory,
    _: &str,
    params: &Value,
) -> RpcResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Join {
        token: String,
    }
    if !params.is_object() {
        return Err(Error::Invalid);
    }
    let Join { token } = Join::deserialize(params)?;
    if token.len() != 8 || !token.bytes().all(|b| ALPHABET.contains(&b)) {
        return Err(Error::Invalid);
    }
    let user = ctx.user;
    memory.invites.check(user)?;
    let db = ctx.db;
    let info = db
        .prepare_cached(
            "SELECT id,title,join_approval,
        (SELECT count(*) FROM conversation_members WHERE conversation_id=c.id),
        EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=c.id AND user_id=?2)
        FROM conversations c WHERE kind='group' AND invite_token=?1",
        )?
        .query_row(params![token, user], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, bool>(4)?,
            ))
        })
        .optional()?;
    let Some((group, title, approval, mut count, member)) = info else {
        memory.invites.failed(user);
        return Err(Error::Rpc(-32014, "Invite unavailable"));
    };
    let state = if member {
        "member"
    } else if approval {
        if db.execute(
            "INSERT INTO group_join_requests(conversation_id,user_id,created_at) VALUES(?,?,?)
            ON CONFLICT DO NOTHING",
            [group, user, now()],
        )? != 0
        {
            publish(ctx, group, user, "pending")?;
        }
        "pending"
    } else {
        add_member(db, group, user)?;
        if consume_request(db, group, user)? {
            publish(ctx, group, user, "accepted")?;
        }
        ctx.changed(group)?;
        count += 1;
        "joined"
    };
    Ok(json!({"conversation":group,"title":title,"member_count":count,"state":state}))
}

pub(super) fn requests(ctx: &View<'_>, group: i64, before: Option<i64>) -> RpcResult {
    manager(ctx, group)?;
    let mut stmt = ctx.db.prepare_cached(
        "SELECT u.id,u.username,u.avatar_revision,a.user_id IS NOT NULL,r.created_at,u.nickname
         FROM group_join_requests r JOIN users u ON u.id=r.user_id
         LEFT JOIN user_avatars a ON a.user_id=u.id
         WHERE r.conversation_id=? AND r.user_id<=? ORDER BY r.user_id DESC LIMIT 51",
    )?;
    let mut requests = stmt
        .query_map([group, crate::storage::page_ceiling(before)], |r| {
            Ok(
                json!({"applicant":{"id":r.get::<_,i64>(0)?,"username":r.get::<_,String>(1)?,
            "avatar":{"revision":r.get::<_,i64>(2)?,"present":r.get::<_,bool>(3)?},
            "nickname":r.get::<_,String>(5)?},"created_at":r.get::<_,i64>(4)?}),
            )
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let next = if requests.len() > 50 {
        requests.pop();
        requests[49]["applicant"]["id"].as_i64()
    } else {
        None
    };
    Ok(json!({"requests":requests,"next":next}))
}

pub(super) fn respond(ctx: &mut Context<'_>, group: i64, user: i64, accept: bool) -> RpcResult {
    manager(ctx, group)?;
    let changed = consume_request(ctx.db, group, user)?;
    if changed {
        if accept {
            add_member(ctx.db, group, user)?;
        }
        publish(
            ctx,
            group,
            user,
            if accept { "accepted" } else { "rejected" },
        )?;
        if accept {
            ctx.changed(group)?;
        }
    }
    Ok(json!({"changed":changed}))
}
