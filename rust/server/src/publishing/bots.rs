use super::keys;
use crate::{Context, Error, RpcResult, View, conversations, now};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DENIED: Error = Error::Rpc(-32009, "Bot permission denied");

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    CreateBot {
        name: String,
        #[serde(default)]
        description: String,
        #[serde(default = "enabled")]
        can_receive: bool,
        #[serde(default = "enabled")]
        can_upload: bool,
    },
    UpdateBot {
        bot_id: i64,
        name: String,
        description: String,
        can_receive: bool,
        can_upload: bool,
    },
    DeleteBot {
        bot_id: i64,
    },
    SetBotBinding {
        bot_id: i64,
        conversation: i64,
        alias: String,
        can_receive: bool,
        can_send: bool,
        can_upload: bool,
    },
    RemoveBotBinding {
        bot_id: i64,
        conversation: i64,
    },
    RotateBotToken {
        bot_id: i64,
    },
    RevokeBotToken {
        bot_id: i64,
    },
}

fn enabled() -> bool {
    true
}

#[derive(Serialize)]
pub(super) struct Bot {
    id: i64,
    conversation: i64,
    name: String,
    description: String,
    pub can_receive: bool,
    pub can_upload: bool,
    active: bool,
}

impl Bot {
    fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            conversation: row.get(1)?,
            name: row.get(2)?,
            description: row.get(3)?,
            can_receive: row.get(4)?,
            can_upload: row.get(5)?,
            active: row.get(6)?,
        })
    }

    fn find(db: &Connection, owner: i64, id: i64) -> Result<Self, Error> {
        if id <= 0 {
            return Err(Error::Invalid);
        }
        db.prepare_cached(BOTS)?
            .query_row([owner, id], Self::row)
            .optional()?
            .ok_or(DENIED)
    }
}

const BOTS: &str =
    "SELECT b.user_id,b.conversation_id,u.nickname,u.signature,b.can_receive,b.can_upload,
            EXISTS(SELECT 1 FROM channel_publish_keys WHERE conversation=b.conversation_id AND owner=b.user_id)
     FROM bots b JOIN users u ON u.id=b.user_id AND u.deleted_at IS NULL
     WHERE owner_id=?1 AND (?2 IS NULL OR user_id=?2) ORDER BY b.user_id DESC";

fn bindings(db: &Connection, id: i64) -> rusqlite::Result<Vec<Value>> {
    db.prepare_cached(
        "SELECT conversation_id,alias,can_receive,can_send,can_upload,visible_after
               FROM bot_bindings WHERE bot_id=? ORDER BY conversation_id",
    )?
    .query_map([id], |row| {
        Ok(json!({
            "conversation":row.get::<_,i64>(0)?, "alias":row.get::<_,String>(1)?,
            "can_receive":row.get::<_,bool>(2)?, "can_send":row.get::<_,bool>(3)?,
            "can_upload":row.get::<_,bool>(4)?, "visible_after":row.get::<_,i64>(5)?,
        }))
    })?
    .collect()
}

pub(crate) fn list(ctx: &View<'_>, method: &str, params: &Value) -> RpcResult {
    if method == "list_bot_bindings" {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Target {
            bot_id: i64,
        }
        let Target { bot_id } = serde_json::from_value(params.clone())?;
        Bot::find(ctx.db, ctx.user, bot_id)?;
        let targets=ctx.db.prepare_cached("SELECT conversation,title,channel FROM bot_targets WHERE bot_id=? ORDER BY conversation")?
            .query_map([bot_id], |row| Ok(json!({"conversation":row.get::<_,i64>(0)?,
                "title":row.get::<_,String>(1)?, "channel":row.get::<_,bool>(2)?})))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok(json!({"bindings":bindings(ctx.db,bot_id)?, "targets":targets}));
    }
    if !params.as_object().is_some_and(|p| p.is_empty()) {
        return Err(Error::Invalid);
    }
    if method == "agent_inbox" {
        let entries = ctx.db.prepare_cached(
            "SELECT bot_id,conversation,name,seen,online,task,session,phase FROM agent_inbox WHERE owner_id=? ORDER BY bot_id,task DESC"
        )?.query_map([ctx.user], |r| Ok(json!({
            "bot_id":r.get::<_,i64>(0)?, "conversation":r.get::<_,i64>(1)?, "name":r.get::<_,String>(2)?,
            "seen":r.get::<_,i64>(3)?, "online":r.get::<_,bool>(4)?, "task":r.get::<_,i64>(5)?,
            "session":r.get::<_,String>(6)?, "phase":r.get::<_,String>(7)?
        })))?.collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok(json!({"entries":entries}));
    }
    let bots = ctx
        .db
        .prepare_cached(BOTS)?
        .query_map(params![ctx.user, None::<i64>], Bot::row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(json!({"bots":bots}))
}

fn validate_profile<'a>(name: &'a str, description: &str) -> Result<&'a str, Error> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > 32
        || name
            .chars()
            .any(|ch| ch.is_control() || chat_protocol::directional(ch))
        || description.chars().count() > 128
        || description.contains('\0')
        || description.contains(chat_protocol::directional)
    {
        return Err(Error::Invalid);
    }
    Ok(name)
}

pub(crate) fn handle(ctx: &mut Context<'_>, method: &str, p: &Value) -> RpcResult {
    let owner = ctx.user;
    let db = ctx.db;
    let mut bot = match serde_json::from_value(json!({(method):p}))? {
        Command::CreateBot {
            name,
            description,
            can_receive,
            can_upload,
        } => {
            let name = validate_profile(&name, &description)?;
            if db
                .prepare_cached("SELECT 1 FROM bots b JOIN users u ON u.id=b.user_id WHERE b.owner_id=? AND u.deleted_at IS NULL LIMIT 1 OFFSET 31")?
                .exists([owner])?
            {
                return Err(Error::Rpc(-32009, "Bot limit reached"));
            }
            let time = now();
            db.execute(
                "INSERT INTO users(username,nickname,signature,password_hash)
                VALUES('bot@'||lower(hex(randomblob(16))),?,?,?)",
                params![name, description, "!".repeat(60)],
            )?;
            let id = db.last_insert_rowid();
            db.execute(
                "INSERT INTO contacts(owner_id,contact_id,created_at) VALUES(?1,?2,?3),(?2,?1,?3)",
                [owner, id, time],
            )?;
            let conversation = conversations::open_direct(ctx, id)?;
            db.execute("INSERT INTO bots(user_id,owner_id,conversation_id,can_receive,can_upload,created_at)
                VALUES(?,?,?,?,?,?)",params![id,owner,conversation,can_receive,can_upload,time])?;
            ctx.notify_all([owner], "friendship", Value::Null);
            ctx.changed(conversation)?;
            Bot::find(db, owner, id)?
        }
        Command::UpdateBot {
            bot_id,
            name,
            description,
            can_receive,
            can_upload,
        } => {
            let name = validate_profile(&name, &description)?;
            let bot = Bot::find(db, owner, bot_id)?;
            let changed = name != bot.name
                || description != bot.description
                || can_receive != bot.can_receive
                || can_upload != bot.can_upload;
            if changed {
                db.execute(
                    "UPDATE users SET nickname=?,signature=? WHERE id=?",
                    params![name, description, bot_id],
                )?;
                db.execute(
                    "UPDATE bots SET can_receive=?,can_upload=? WHERE user_id=?",
                    params![can_receive, can_upload, bot_id],
                )?;
                ctx.notify_all([owner], "friendship", Value::Null);
                ctx.changed(bot.conversation)?;
            }
            return Ok(json!({"changed":changed}));
        }
        Command::DeleteBot { bot_id } => {
            let bot = Bot::find(db, owner, bot_id)?;
            let groups = db
                .prepare_cached("SELECT conversation_id FROM bot_bindings WHERE bot_id=?")?
                .query_map([bot_id], |row| row.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            db.execute("UPDATE users SET deleted_at=?,signature='',avatar_revision=avatar_revision+1 WHERE id=?", [now(),bot_id])?;
            ctx.notify_all([owner], "friendship", Value::Null);
            ctx.changed(bot.conversation)?;
            for group in groups {
                ctx.changed(group)?;
            }
            return Ok(json!({"changed":true}));
        }
        Command::SetBotBinding {
            bot_id,
            conversation,
            alias,
            can_receive,
            can_send,
            can_upload,
        } => {
            if conversation <= 0
                || !(1..=32).contains(&alias.len())
                || !alias
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
            {
                return Err(Error::Invalid);
            }
            Bot::find(db, owner, bot_id)?;
            if db.execute(
                include_str!("../../../../common/sql/bind_bot.sql"),
                params![
                    owner,
                    bot_id,
                    conversation,
                    alias,
                    can_receive,
                    can_send,
                    can_upload
                ],
            )? == 0
            {
                return Err(DENIED);
            }
            ctx.changed(conversation)?;
            return Ok(json!({"changed":true}));
        }
        Command::RemoveBotBinding {
            bot_id,
            conversation,
        } => {
            if conversation <= 0 {
                return Err(Error::Invalid);
            }
            Bot::find(db, owner, bot_id)?;
            let changed = db.execute(
                "DELETE FROM bot_bindings WHERE bot_id=? AND conversation_id=?",
                [bot_id, conversation],
            )? != 0;
            if changed {
                ctx.changed(conversation)?;
            }
            return Ok(json!({"changed":changed}));
        }
        action @ (Command::RotateBotToken { bot_id } | Command::RevokeBotToken { bot_id }) => {
            let bot = Bot::find(db, owner, bot_id)?;
            let changed = db.execute(
                "DELETE FROM channel_publish_keys WHERE conversation=? AND owner=?",
                [bot.conversation, bot.id],
            )? != 0;
            if matches!(action, Command::RevokeBotToken { .. }) {
                return Ok(json!({"changed":changed}));
            }
            bot
        }
    };
    let (token, digest) = keys::token();
    db.execute(
        "INSERT INTO channel_publish_keys(conversation,owner,name,digest,created_at)
        VALUES(?,?,'bot',?,?)",
        params![bot.conversation, bot.id, digest, now()],
    )?;
    bot.active = true;
    Ok(json!({"bot":bot,"token":token}))
}

pub(super) struct Grant {
    pub bot: Bot,
    pub sender: keys::Publisher,
}

impl Grant {
    pub fn authenticate(db: &Connection, digest: &str) -> Result<Self, Error> {
        db.prepare_cached(
            "SELECT u.id,b.conversation_id,u.nickname,u.signature,b.can_receive,b.can_upload,
                    1,b.owner_id,k.id,u.username
             FROM channel_publish_keys k
             JOIN bots b ON b.user_id=k.owner AND b.conversation_id=k.conversation
             JOIN users u ON u.id=b.user_id AND u.deleted_at IS NULL
             JOIN users o ON o.id=b.owner_id AND o.deleted_at IS NULL
             WHERE k.digest=?",
        )?
        .query_row([digest], |row| {
            let bot = Bot::row(row)?;
            Ok(Self {
                sender: keys::Publisher {
                    key: row.get(8)?,
                    conversation: bot.conversation,
                    user: bot.id,
                    username: row.get(9)?,
                    action: None,
                },
                bot,
            })
        })
        .optional()?
        .ok_or(DENIED)
    }

    pub fn profile(db: &mut Connection, digest: &str) -> RpcResult {
        let tx = db.transaction()?;
        let grant = Self::authenticate(&tx, digest)?;
        let targets = tx.prepare_cached(
            "SELECT conversation,title,channel,alias,can_receive,can_send,can_upload FROM bot_capabilities WHERE bot_id=? ORDER BY conversation"
        )?.query_map([grant.bot.id], |r| Ok(json!({
            "conversation":r.get::<_,i64>(0)?, "title":r.get::<_,String>(1)?, "channel":r.get::<_,bool>(2)?,
            "alias":r.get::<_,String>(3)?, "can_receive":r.get::<_,bool>(4)?,
            "can_send":r.get::<_,bool>(5)?, "can_upload":r.get::<_,bool>(6)?
        })))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let (seen, online) = tx
            .query_row(
                "SELECT seen,unixepoch()-seen BETWEEN 0 AND 90 FROM agent_snapshots WHERE key_id=?",
                [grant.sender.key],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?
            .unwrap_or_default();
        Ok(json!({"ok":true,"bot":grant.bot,"targets":targets,"last_seen":seen,"online":online}))
    }

    pub fn report(&self, db: &mut Connection, tasks: &str) -> RpcResult {
        let tx = self.inbox(db)?;
        let sql = include_str!("../../../../common/sql/save_agent.sql");
        if tx.execute(sql, params![self.sender.key, tasks])? == 0 {
            return Err(Error::Invalid);
        }
        tx.commit()?;
        Ok(json!({"ok":true}))
    }

    fn inbox<'a>(&self, db: &'a mut Connection) -> Result<rusqlite::Transaction<'a>, Error> {
        let tx = db.transaction()?;
        self.sender.verify(&tx)?;
        if !tx
            .prepare_cached("SELECT 1 FROM bots WHERE user_id=? AND can_receive")?
            .exists([self.bot.id])?
        {
            return Err(INBOX_DENIED);
        }
        Ok(tx)
    }

    pub fn updates(
        &self,
        db: &mut Connection,
        offset: i64,
        extended: bool,
    ) -> Result<Vec<Value>, Error> {
        let tx = self.inbox(db)?;
        let mut stmt = tx.prepare_cached(INBOX)?;
        let mut rows = stmt.query(params![self.bot.id, offset, extended, false])?;
        let mut updates = Vec::new();
        while let Some(row) = rows.next()? {
            updates.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
        }
        Ok(updates)
    }

    pub fn file(&self, db: &mut Connection, id: i64) -> Result<Value, Error> {
        let tx = self.inbox(db)?;
        let (key, size, checksum) = tx
            .prepare_cached(INBOX)?
            .query_row(params![self.bot.id, id, true, true], |r| {
                Ok((
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .optional()?
            .ok_or(INBOX_DENIED)?;
        let url = crate::attachments::download_url(&key.ok_or(INBOX_DENIED)?)?;
        Ok(json!({"ok":true,"url":url,"size":size,"checksum":checksum}))
    }
}

const INBOX: &str = include_str!("../../../../common/sql/bot_inbox.sql");
const INBOX_DENIED: Error = Error::Rpc(-32020, "Bot inbox unavailable");
