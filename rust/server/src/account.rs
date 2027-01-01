use crate::{
    Context, Error, RpcResult, State, View, contacts, conversations, now,
    session::{self, Login, Peer, Status},
    storage::Database,
};
use axum::extract::ws::Utf8Bytes;
use chat_protocol::{valid_password, valid_username};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, OnceLock};
use tokio::sync::{Semaphore, mpsc, watch};

pub const LIFETIME: i64 = 30 * 24 * 3600 * 1000;
pub const EXPIRED: Error = Error::Rpc(-32016, "Login session no longer valid");
const INCORRECT: Error = Error::Rpc(-32017, "Current password is incorrect");
const DUMMY: &str = "$2b$12$N9qo8uLOickgx2ZMRZoMyeIjZAgcfl7p92ldGxad68LJZdL17lhWy";
static PASSWORDS: Semaphore = Semaphore::const_new(8);

pub struct Client {
    pub id: u64,
    pub events: mpsc::Sender<Utf8Bytes>,
    pub close: watch::Sender<Status>,
    pub peer: OnceLock<Arc<Peer>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credentials {
    username: String,
    password: String,
    device_secret: Option<String>,
    device_name: Option<String>,
    client_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resume {
    token: String,
    device_secret: Option<String>,
}

fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn token_digest(token: &str) -> Result<String, Error> {
    if token.len() != 64 || !token.bytes().all(|c| matches!(c,b'a'..=b'f'|b'0'..=b'9')) {
        return Err(Error::Invalid);
    }
    Ok(digest(token))
}

fn device_digest(secret: Option<&str>) -> Result<String, Error> {
    secret.map_or_else(|| Ok(String::new()), token_digest)
}

async fn compute<T: Send + 'static>(
    work: impl FnOnce() -> bcrypt::BcryptResult<T> + Send + 'static,
) -> Result<T, Error> {
    let slot = PASSWORDS
        .try_acquire()
        .map_err(|_| Error::Rpc(-32018, "Password service is busy"))?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        work().map_err(|_| Error::Server)
    })
    .await
    .map_err(|_| Error::Server)?
}

pub async fn register(db: &Database, p: Value) -> RpcResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Register {
        username: String,
        password: String,
    }
    let Register {
        username,
        password: secret,
    } = serde_json::from_value(p)?;
    if !valid_password(&secret) || !valid_username(&username) {
        return Err(Error::Invalid);
    }
    let hash = compute(move || bcrypt::hash(secret, 12)).await?;
    db.run(move |state| {
        let created = state.db.execute(
            "INSERT INTO users(username,password_hash) VALUES(?,?) ON CONFLICT(username) DO NOTHING",
            [username, hash],
        )?;
        if created == 0 {
            return Err(Error::Rpc(-32002, "Username already exists"));
        }
        Ok(json!({"user": state.db.last_insert_rowid()}))
    }).await
}

fn refused() -> Value {
    json!({
        "authenticated": false, "user": 0, "session": 0,
        "avatar_revision": 0, "has_avatar": false, "token": ""
    })
}

struct NewSession {
    user: i64,
    password_hash: String,
    device_name: Option<String>,
    client_type: Option<String>,
}

impl NewSession {
    fn create(
        &self,
        db: &rusqlite::Connection,
        hash: &str,
        device: &str,
        time: i64,
    ) -> Result<bool, Error> {
        let changed = db.execute(
            "INSERT INTO login_sessions(user_id,token_hash,installation,device_name,client_type,created_at,last_seen)
             SELECT id,?3,?4,coalesce(?5,'Unknown device'),coalesce(?6,'CLI'),?7,?7
             FROM users WHERE id=?1 AND password_hash=?2 AND deleted_at IS NULL",
            params![self.user, self.password_hash, hash, device, self.device_name, self.client_type, time],
        )?;
        Ok(changed != 0)
    }
}

async fn verify(db: &Database, credentials: Credentials) -> Result<Option<NewSession>, Error> {
    let Credentials {
        username,
        password: secret,
        device_name,
        client_type,
        ..
    } = credentials;
    if !valid_password(&secret)
        || username.is_empty()
        || device_name.as_ref().is_some_and(|n| n.len() > 128)
        || client_type.as_ref().is_some_and(|n| n.len() > 48)
    {
        return Err(Error::Invalid);
    }
    let account = db
        .read(move |db| {
            let row = db
                .query_row(
                    "SELECT id,password_hash FROM users WHERE username=? AND deleted_at IS NULL
                     AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=users.id)",
                    [username],
                    |r| {
                        Ok(NewSession {
                            user: r.get(0)?,
                            password_hash: r.get(1)?,
                            device_name,
                            client_type,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
        .await?;
    let hash = account
        .as_ref()
        .map_or_else(|| DUMMY.to_owned(), |a| a.password_hash.clone());
    if compute(move || bcrypt::verify(secret, &hash)).await? {
        Ok(account)
    } else {
        Ok(None)
    }
}

fn load_login(
    db: &rusqlite::Connection,
    hash: &str,
    device: &str,
    time: i64,
) -> Result<Login, Error> {
    let mut login = db.query_row(
        "SELECT s.id,s.created_at,u.id,u.username,s.last_seen FROM login_sessions s JOIN users u ON u.id=s.user_id
         WHERE s.token_hash=? AND s.installation=? AND s.revoked_at IS NULL
           AND s.created_at>? AND u.deleted_at IS NULL",
        params![hash, device, time - LIFETIME],
        |r| Ok(Login {
            id: r.get(0)?,
            expires: r.get::<_, i64>(1)? + LIFETIME,
            user: r.get(2)?,
            username: r.get(3)?,
            device: device.to_owned(),
            seen: r.get::<_, i64>(4)?.into(),
        }),
    ).optional()?.ok_or(EXPIRED)?;
    let seen = login.seen.get_mut();
    *seen = Login::touch(db, login.id, *seen, time)?;
    Ok(login)
}

pub async fn authenticate(db: &Database, client: &Client, resume: bool, p: Value) -> RpcResult {
    if client.peer.get().is_some() {
        return Err(Error::Rpc(-32003, "Already authenticated"));
    }
    let (token, installation, creation) = if resume {
        let auth = serde_json::from_value::<Resume>(p)?;
        (
            auth.token,
            device_digest(auth.device_secret.as_deref())?,
            None,
        )
    } else {
        let credentials: Credentials = serde_json::from_value(p)?;
        let device = device_digest(credentials.device_secret.as_deref())?;
        let Some(session) = verify(db, credentials).await? else {
            return Ok(refused());
        };
        let token = hex::encode(rand::random::<[u8; 32]>());
        (token, device, Some(session))
    };
    let hash = token_digest(&token)?;
    let id = client.id;
    let (events, close) = (client.events.clone(), client.close.clone());
    let (result, peer) = db
        .run(move |state| {
            let time = now();
            let tx = state.db.transaction()?;
            if let Some(create) = creation
                && !create.create(&tx, &hash, &installation, time)?
            {
                return Ok((refused(), None));
            }
            let login = load_login(&tx, &hash, &installation, time)?;
            let profile = contacts::user(&tx, login.user)?;
            tx.commit()?;
            let result = json!({
                "authenticated": true, "user": login.user, "session": login.id,
                "avatar_revision": profile["avatar_revision"], "has_avatar": profile["has_avatar"],
                "token": if resume { "" } else { &token }
            });
            let peer = Arc::new(Peer {
                login,
                events,
                close,
            });
            connect(state, id, peer.clone(), resume)?;
            Ok((result, Some(peer)))
        })
        .await?;
    if let Some(peer) = peer {
        let _ = client.peer.set(peer);
    }
    Ok(result)
}

fn connect(s: &mut State, id: u64, peer: Arc<Peer>, resume: bool) -> Result<(), Error> {
    let user = peer.login.user;
    if s.peers.for_user(user).next().is_none() {
        s.presence(user, true)?;
    } else if !resume {
        let event = session::event("login_sessions_changed", Value::Null);
        for (_, p) in s.peers.for_user(user) {
            p.send(&event);
        }
    }
    s.peers.insert(id, peer);
    Ok(())
}

pub fn sessions(ctx: &View<'_>, _: &str, _: &Value) -> RpcResult {
    let rows=ctx.db.prepare_cached("SELECT id,device_name,client_type,created_at,last_seen,id=?2 FROM login_sessions
        WHERE user_id=?1 AND revoked_at IS NULL AND created_at>?3 ORDER BY id=?2 DESC,last_seen DESC,id DESC")?
        .query_map([ctx.user,ctx.login,now()-LIFETIME],|r| Ok(json!({
            "id":r.get::<_,i64>(0)?, "device_name":r.get::<_,String>(1)?, "client_type":r.get::<_,String>(2)?,
            "created_at":r.get::<_,i64>(3)?, "last_seen":r.get::<_,i64>(4)?, "current":r.get::<_,bool>(5)?
        })))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"sessions":rows}))
}

pub fn handle(ctx: &mut Context<'_>, method: &str, p: &Value) -> RpcResult {
    let target = match method {
        "logout_session" => Some(ctx.login),
        "revoke_login_session" if p.as_object().is_none_or(|obj| obj.len() != 1) => {
            return Err(Error::Invalid);
        }
        "revoke_login_session" => Some(
            p["session"]
                .as_i64()
                .filter(|&n| n > 0 && n != ctx.login)
                .ok_or(Error::Invalid)?,
        ),
        "revoke_other_login_sessions" => None,
        _ => return Err(Error::NotFound),
    };
    revoke(ctx, target)?;
    let changed = !ctx.revoked.is_empty();
    if changed {
        ctx.notify([ctx.user], "login_sessions_changed", Value::Null);
    }
    Ok(json!({"changed":changed}))
}

fn revoke(ctx: &mut Context<'_>, target: Option<i64>) -> Result<(), Error> {
    let time = now();
    ctx.revoked = ctx
        .db
        .prepare_cached(
            "UPDATE login_sessions SET revoked_at=?4 WHERE user_id=?1 AND revoked_at IS NULL
        AND created_at>?5 AND CASE WHEN ?3 IS NULL THEN id<>?2 ELSE id=?3 END RETURNING id",
        )?
        .query_map(
            params![ctx.user, ctx.login, target, time, time - LIFETIME],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    Ok(())
}

pub async fn update(db: &Database, id: u64, delete: bool, p: Value) -> RpcResult {
    if p.as_object()
        .is_none_or(|fields| fields.len() != if delete { 1 } else { 2 })
    {
        return Err(Error::Invalid);
    }
    let (secret, next) = if delete {
        (&p["password"], None)
    } else {
        (
            &p["current_password"],
            Some(p["new_password"].as_str().ok_or(Error::Invalid)?.to_owned()),
        )
    };
    let secret = secret.as_str().ok_or(Error::Invalid)?.to_owned();
    if !valid_password(&secret) || next.as_deref().is_some_and(|new| !valid_password(new)) {
        return Err(Error::Invalid);
    }
    let previous = db
        .write(id, move |ctx| {
            Ok(ctx.db.query_row(
                "SELECT password_hash FROM users WHERE id=?",
                [ctx.user],
                |r| r.get::<_, String>(0),
            )?)
        })
        .await?;
    let hash = previous.clone();
    if !compute(move || bcrypt::verify(secret, &hash)).await? {
        return Err(INCORRECT);
    }
    let replacement = match next {
        Some(secret) => compute(move || bcrypt::hash(secret, 12)).await?,
        None => "*".repeat(60),
    };
    db.write(id, move |ctx| {
            let updated = ctx.db.execute(
                "UPDATE users SET password_hash=? WHERE id=? AND password_hash=? AND deleted_at IS NULL",
                params![replacement, ctx.user, previous],
            )?;
            if updated == 0 {
                return Err(INCORRECT);
            }
            if delete {
                return delete_account(ctx);
            }
            revoke(ctx, None)?;
            ctx.notify([ctx.user], "login_sessions_changed", Value::Null);
            Ok(json!({"changed": true}))
    }).await
}

fn delete_account(ctx: &mut Context<'_>) -> RpcResult {
    let u = ctx.user;
    let db = ctx.db;
    let ids = |sql: &str| {
        db.prepare(sql)?
            .query_map([u], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()
    };
    let mut audience = contacts::audience(db, u)?;
    let peers = ids(
        "SELECT contact_id FROM contacts WHERE owner_id=?1 UNION SELECT CASE WHEN requester_id=?1 THEN recipient_id ELSE requester_id END FROM friend_requests WHERE requester_id=?1 OR recipient_id=?1",
    )?;
    audience.extend(&peers);
    ctx.notify(peers, "friendship", Value::Null);
    ctx.revoked = ids("DELETE FROM login_sessions WHERE user_id=? RETURNING id")?;
    let groups=db.prepare("SELECT c.id,c.owner_id=?1,(SELECT user_id FROM conversation_members s WHERE c.kind='group' AND s.conversation_id=c.id AND s.user_id<>?1
            AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=s.user_id) ORDER BY s.is_admin DESC,s.rowid LIMIT 1)
        FROM conversations c JOIN conversation_members m ON c.id=m.conversation_id WHERE m.user_id=?1 AND c.kind IN ('group','channel')")?
        .query_map([u],|r|Ok((r.get(0)?,r.get::<_,bool>(1)?,r.get::<_,Option<i64>>(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for (group, owner, next) in groups {
        if owner {
            let Some(next) = next else {
                conversations::erase_and_notify(ctx, group)?;
                continue;
            };
            conversations::transfer_ownership(db, group, u, next)?;
        }
        conversations::remove_membership(db, group, u)?;
        ctx.changed(group)?;
    }
    for group in ids("DELETE FROM group_join_requests WHERE user_id=? RETURNING conversation_id")? {
        ctx.changed(group)?;
    }
    for sql in [
        "DELETE FROM contacts WHERE owner_id=?1 OR contact_id=?1",
        "DELETE FROM friend_requests WHERE requester_id=?1 OR recipient_id=?1",
        "DELETE FROM friend_groups WHERE owner_id=?",
        "DELETE FROM conversation_folders WHERE owner_id=?",
        "DELETE FROM conversation_drafts WHERE user_id=?",
        "DELETE FROM message_bookmarks WHERE user_id=?",
        "DELETE FROM group_member_mutes WHERE user_id=?",
        "DELETE FROM user_blocks WHERE owner_id=?1 OR blocked_id=?1",
    ] {
        db.execute(sql, [u])?;
    }
    let cleared = db.execute("DELETE FROM user_avatars WHERE user_id=?", [u])? != 0;
    db.execute("UPDATE attachment_uploads SET state='discarding',touched=? WHERE user_id=? AND state<>'discarding'",[now(),u])?;
    let revision:i64=db.query_row("UPDATE users SET username='@deleted:'||id,nickname='已注销用户',signature='',avatar_revision=avatar_revision+?,deleted_at=? WHERE id=? RETURNING avatar_revision",
        params![cleared,now(),u],|r|r.get(0))?;
    ctx.notify(
        audience.iter().copied(),
        "profile_changed",
        json!({"user":u}),
    );
    if cleared {
        ctx.notify(
            audience,
            "avatar",
            json!({"user":u,"avatar_revision":revision,"has_avatar":false}),
        );
    }
    Ok(json!({"deleted":true}))
}
