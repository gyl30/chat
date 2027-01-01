use crate::{Context, Error, RpcResult, now};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(super) const DENIED: Error = Error::Rpc(-32009, "Channel permission denied");

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Action {
    CreatePublishKey { conversation: i64, name: String },
    ListPublishKeys { conversation: i64 },
    RevokePublishKey { conversation: i64, key_id: i64 },
}

pub(super) fn token() -> (String, String) {
    let token = format!("chat_pub_{}", hex::encode(rand::random::<[u8; 32]>()));
    let digest = hex::encode(Sha256::digest(token.as_bytes()));
    (token, digest)
}

pub(crate) fn handle(ctx: &mut Context<'_>, method: &str, p: &Value) -> RpcResult {
    let action: Action = serde_json::from_value(json!({(method):p}))?;
    let conversation = match &action {
        Action::CreatePublishKey { conversation, .. }
        | Action::ListPublishKeys { conversation }
        | Action::RevokePublishKey { conversation, .. } => *conversation,
    };
    if conversation <= 0 {
        return Err(Error::Invalid);
    }
    let db = ctx.db;
    if !db
        .prepare_cached("SELECT 1 FROM conversations WHERE id=? AND kind='channel' AND owner_id=?")?
        .exists([conversation, ctx.user])?
    {
        return Err(DENIED);
    }
    match action {
        Action::CreatePublishKey { name, .. } => {
            let name = name.trim();
            if name.is_empty()
                || name.len() > 128
                || name
                    .chars()
                    .any(|c| c.is_control() || chat_protocol::directional(c))
            {
                return Err(Error::Invalid);
            }
            let (token, digest) = token();
            let created_at = now();
            let inserted = db.execute(
                "INSERT INTO channel_publish_keys(conversation,owner,name,digest,created_at)
                SELECT ?1,?2,?3,?4,?5 WHERE (SELECT count(*) FROM channel_publish_keys WHERE conversation=?1)<32",
                params![conversation,ctx.user,name,digest,created_at],
            )?;
            if inserted == 0 {
                return Err(Error::Rpc(-32009, "Publish key limit reached"));
            }
            Ok(
                json!({"key_id":db.last_insert_rowid(),"name":name,"token":token,"created_at":created_at}),
            )
        }
        Action::ListPublishKeys { .. } => {
            let mut stmt = db.prepare_cached(
                "SELECT id,name,created_at,coalesce(last_used_at,0) FROM channel_publish_keys
                 WHERE conversation=? AND owner=? ORDER BY id DESC",
            )?;
            let keys = stmt
                .query_map([conversation, ctx.user], |r| {
                    Ok(json!({
                        "key_id": r.get::<_,i64>(0)?, "name": r.get::<_,String>(1)?,
                        "created_at": r.get::<_,i64>(2)?, "last_used_at": r.get::<_,i64>(3)?
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!({"keys":keys}))
        }
        Action::RevokePublishKey { key_id, .. } => {
            if key_id <= 0 {
                return Err(Error::Invalid);
            }
            let changed = db.execute(
                "DELETE FROM channel_publish_keys WHERE id=? AND conversation=? AND owner=?",
                [key_id, conversation, ctx.user],
            )? != 0;
            Ok(json!({"changed":changed}))
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum BotAction {
    Send,
    Upload,
    Edit(i64),
    Typing,
}

const FORBIDDEN: Error = Error::Rpc(-32020, "Bot permission denied");

#[derive(Clone)]
pub(crate) struct Publisher {
    pub key: i64,
    pub conversation: i64,
    pub user: i64,
    pub username: String,
    pub(super) action: Option<BotAction>,
}

impl Publisher {
    pub fn lookup(db: &Connection, channel: i64, digest: &str) -> Result<Self, Error> {
        db.prepare_cached(
            "SELECT k.id,k.owner,u.username FROM channel_publish_keys k
            JOIN conversations c ON c.id=k.conversation AND c.kind='channel' AND c.owner_id=k.owner
            JOIN users u ON u.id=k.owner AND u.deleted_at IS NULL
            WHERE k.conversation=? AND k.digest=?",
        )?
        .query_row(params![channel, digest], |r| {
            Ok(Self {
                key: r.get(0)?,
                conversation: channel,
                user: r.get(1)?,
                username: r.get(2)?,
                action: None,
            })
        })
        .optional()?
        .ok_or(DENIED)
    }
    fn actor(&self, db: &Connection, action: BotAction) -> Result<(i64, String), Error> {
        let edit = match action {
            BotAction::Edit(id) => id,
            _ => 0,
        };
        db.prepare_cached(include_str!("../../../../common/sql/bot_target.sql"))?
            .query_row(
                params![
                    self.key,
                    self.conversation,
                    matches!(action, BotAction::Upload),
                    edit,
                    matches!(action, BotAction::Typing)
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(FORBIDDEN)
    }

    pub(super) fn target(
        mut self,
        db: &Connection,
        conversation: i64,
        action: BotAction,
    ) -> Result<Self, Error> {
        self.conversation = conversation;
        (self.user, self.username) = self.actor(db, action)?;
        self.action = Some(action);
        Ok(self)
    }

    pub fn verify(&self, db: &Connection) -> Result<(), Error> {
        if let Some(action) = self.action {
            if self.actor(db, action)?.0 != self.user {
                return Err(FORBIDDEN);
            }
            return Ok(());
        }
        let active = db
            .prepare_cached(
                "SELECT 1 FROM channel_publish_keys k
             JOIN conversations c ON c.id=k.conversation
             JOIN users u ON u.id=k.owner AND u.deleted_at IS NULL
             WHERE k.id=? AND k.conversation=? AND k.owner=? AND (
                 (c.kind='channel' AND c.owner_id=k.owner)
                 OR (c.kind='direct' AND EXISTS(
                    SELECT 1 FROM bots b JOIN users o ON o.id=b.owner_id AND o.deleted_at IS NULL
                    WHERE b.user_id=k.owner AND b.conversation_id=k.conversation)))",
            )?
            .exists([self.key, self.conversation, self.user])?;
        if active { Ok(()) } else { Err(DENIED) }
    }
}
