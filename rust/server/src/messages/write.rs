use super::{
    NO_CONVERSATION, UNAVAILABLE, audience, bundles, message, parse, polls, publish, reactions,
};
use crate::{Context, Error, RpcResult, conversations::can_send, now};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    conversation: i64,
    client_id: i64,
    text: Option<String>,
    reply_to: Option<i64>,
    forward: Option<i64>,
    bundle: Option<Vec<i64>>,
    poll_options: Option<Vec<String>>,
    poll_settings: Option<polls::Settings>,
    #[serde(default)]
    markdown: bool,
    #[serde(default)]
    mention_all: bool,
    upload: Option<i64>,
    caption: Option<String>,
}

enum Content {
    Text {
        body: String,
        markdown: bool,
        mention_all: bool,
    },
    Forward(i64),
    Bundle(Vec<i64>),
    Poll(polls::Poll),
    Attachment {
        key: String,
        caption: Option<String>,
    },
}

impl Content {
    fn kind(&self) -> &'static str {
        match self {
            Self::Poll(_) => "poll",
            Self::Bundle(_) => "bundle",
            _ => "message",
        }
    }
}

fn valid_text(text: &str) -> bool {
    !text.is_empty() && !text.contains('\0')
}

pub(super) fn send(ctx: &mut Context<'_>, params: &Value) -> RpcResult {
    if !params["poll_settings"].is_null() && !params["poll_settings"].is_object() {
        return Err(Error::Invalid);
    }
    let p: Request = parse(params)?;
    if p.upload.is_some()
        || p.caption.is_some()
        || (p.poll_settings.is_some() && p.poll_options.is_none())
    {
        return Err(Error::Invalid);
    }
    let plain = !p.markdown && !p.mention_all && p.reply_to.is_none();
    let content = match (p.text, p.forward, p.bundle, p.poll_options) {
        (Some(body), None, None, None) if valid_text(&body) => Content::Text {
            body,
            markdown: p.markdown,
            mention_all: p.mention_all,
        },
        (None, Some(id), None, None) if plain && id > 0 => Content::Forward(id),
        (None, None, Some(mut ids), None) if plain && (2..=50).contains(&ids.len()) => {
            ids.sort_unstable();
            if ids[0] <= 0 || ids.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(Error::Invalid);
            }
            Content::Bundle(ids)
        }
        (Some(question), None, None, Some(options)) if plain => {
            Content::Poll(polls::Poll::new(question, options, p.poll_settings)?)
        }
        _ => return Err(Error::Invalid),
    };
    insert(ctx, p.conversation, p.client_id, p.reply_to, content)
}

pub(crate) fn attachment(
    ctx: &mut Context<'_>,
    conversation: i64,
    client_id: i64,
    object_key: &str,
    reply_to: Option<i64>,
    caption: Option<&str>,
) -> RpcResult {
    if caption.is_some_and(|s| s.trim().is_empty() || s.contains('\0') || s.chars().count() > 1024)
    {
        return Err(Error::Invalid);
    }
    insert(
        ctx,
        conversation,
        client_id,
        reply_to,
        Content::Attachment {
            key: object_key.to_owned(),
            caption: caption.map(str::to_owned),
        },
    )
}

struct Source {
    body: String,
    author: Option<i64>,
    key: Option<String>,
    caption: Option<String>,
    markdown: bool,
}

fn source(ctx: &Context<'_>, content: &Content) -> Result<Source, Error> {
    let body = match content {
        Content::Text { body, .. } => body.as_str(),
        Content::Poll(poll) => &poll.question,
        Content::Bundle(_) => "聊天记录",
        Content::Attachment { key, caption } => {
            return ctx
                .db
                .query_row(
                    "SELECT filename FROM files WHERE object_key=?1 AND uploader_id=?2
                AND (?3 IS NULL OR duration_ms IS NULL)
                AND NOT EXISTS(SELECT 1 FROM attachment_cleanup WHERE object_key=?1 AND reserved_at=0)",
                    params![key, ctx.user, caption],
                    |r| {
                        Ok(Source {
                            body: r.get(0)?,
                            author: None,
                            key: Some(key.clone()),
                            caption: caption.clone(),
                            markdown: false,
                        })
                    },
                )
                .optional()?
                .ok_or(NO_CONVERSATION);
        }
        Content::Forward(id) => {
            return ctx
                .db
                .query_row(
                    "SELECT m.body,coalesce(m.original_sender,m.sender_id),ref.object_key,m.caption,m.markdown
                FROM readable_messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
                LEFT JOIN message_attachments ref ON ref.message_id=m.id
                WHERE m.id=?1 AND own.user_id=?2 AND m.id>own.visible_after AND NOT m.deleted AND m.content='message'",
                    [*id, ctx.user],
                    |r| {
                        Ok(Source {
                            body: r.get(0)?,
                            author: r.get(1)?,
                            key: r.get(2)?,
                            caption: r.get(3)?,
                            markdown: r.get(4)?,
                        })
                    },
                )
                .optional()?
                .ok_or(NO_CONVERSATION);
        }
    };
    Ok(Source {
        body: body.to_owned(),
        author: None,
        key: None,
        caption: None,
        markdown: matches!(content, Content::Text { markdown: true, .. }),
    })
}

fn insert(
    ctx: &mut Context<'_>,
    conversation: i64,
    client_id: i64,
    reply_to: Option<i64>,
    content: Content,
) -> RpcResult {
    if conversation <= 0 || client_id <= 0 || reply_to.is_some_and(|id| id <= 0) {
        return Err(Error::Invalid);
    }
    let db = ctx.db;
    let user = ctx.user;
    let forward = if let Content::Forward(id) = content {
        Some(id)
    } else {
        None
    };
    let existing = db
        .prepare_cached(
            "SELECT m.id,m.conversation_id=?3 AND m.content=?4 AND m.forward_source IS ?5 AND
               (?5 IS NOT NULL OR m.deleted OR EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id)=?6),
               own.visible_after
         FROM messages m LEFT JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1
         WHERE m.sender_id=?1 AND m.client_id=?2",
        )?
        .query_row(
            params![
                user, client_id, conversation, content.kind(), forward,
                matches!(content, Content::Attachment { .. })
            ],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?, r.get::<_, Option<i64>>(2)?)),
        )
        .optional()?;
    if let Some((id, compatible, watermark)) = existing {
        if !compatible {
            return Err(Error::Invalid);
        }
        if id <= watermark.ok_or(NO_CONVERSATION)? {
            return Ok(
                json!({"id":id,"conversation":conversation,"from":user,"client_id":client_id,"hidden":true}),
            );
        }
        return message(db, user, id);
    }
    can_send(ctx, conversation)?;
    let mention_all = matches!(
        content,
        Content::Text {
            mention_all: true,
            ..
        }
    );
    if mention_all || matches!(content, Content::Poll(_)) {
        let allowed: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations c
            JOIN conversation_members own ON own.conversation_id=c.id
            WHERE c.id=?1 AND own.user_id=?2 AND ((c.kind='group' AND (NOT ?3 OR c.owner_id=?2 OR own.is_admin))
              OR (c.kind='channel' AND c.owner_id=?2 AND NOT ?3)))",
            params![conversation, user, mention_all],
            |r| r.get(0),
        )?;
        if !allowed {
            return Err(NO_CONVERSATION);
        }
    }
    let src = source(ctx, &content)?;
    let timestamp = now();
    db.prepare_cached(
        "INSERT INTO messages(sender_id,conversation_id,client_id,body,reply_to_id,created_at,
            forward_source,original_sender,markdown,mention_all,content,caption)
        VALUES(?1,?2,?3,?4,(SELECT m.id FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
            WHERE m.id=?5 AND m.conversation_id=?2 AND own.user_id=?1 AND NOT m.deleted AND m.id>own.visible_after),
            ?6,?7,?8,?9,?10,?11,?12)",
    )?
        .execute(params![
        user, conversation, client_id, src.body, reply_to, timestamp, forward,
        src.author, src.markdown, mention_all, content.kind(), src.caption
    ])?;
    let id = db.last_insert_rowid();
    match content {
        Content::Poll(poll) => poll.save(db, id)?,
        Content::Bundle(ids) => bundles::save(ctx, id, &ids)?,
        Content::Text { body, .. } if body.contains('@') => mentions(db, conversation, id, &body)?,
        _ => {}
    }
    if let Some(key) = src.key {
        db.execute(
            "INSERT INTO message_attachments(message_id,object_key,conversation_id,kind)
            SELECT ?1,object_key,?2,CASE WHEN duration_ms IS NOT NULL THEN 'voice'
            WHEN media_type LIKE 'image/%' THEN 'image' ELSE 'file' END FROM files WHERE object_key=?3",
            params![id, conversation, key],
        )?;
    }
    db.prepare_cached("UPDATE conversations SET activity=max(activity+1,?1) WHERE id=?2")?
        .execute([timestamp, conversation])?;
    let value = message(db, user, id)?;
    publish(ctx, "message", conversation, id, value.clone())?;
    Ok(value)
}

fn mentions(db: &Connection, conversation: i64, id: i64, text: &str) -> Result<(), Error> {
    db.execute("DELETE FROM message_mentions WHERE message_id=?", [id])?;
    if !text.contains('@') {
        return Ok(());
    }
    let candidates = db
        .prepare_cached(
            "SELECT u.id,u.username FROM conversation_members m JOIN users u ON u.id=m.user_id
        JOIN conversations c ON c.id=m.conversation_id WHERE c.id=? AND c.kind='group' AND instr(?,'@'||u.username)>0
        ORDER BY length(CAST(u.username AS BLOB)) DESC",
        )?
        .query_map(params![conversation, text], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut end = 0;
    for (offset, _) in text.match_indices('@') {
        if offset < end
            || text[..offset]
                .chars()
                .next_back()
                .is_some_and(chat_protocol::mention_word)
        {
            continue;
        }
        let suffix = &text[offset + 1..];
        if let Some((user, name)) = candidates.iter().find(|(_, name)| {
            suffix
                .strip_prefix(name)
                .is_some_and(|rest| !rest.chars().next().is_some_and(chat_protocol::mention_word))
        }) {
            db.execute("INSERT INTO message_mentions(message_id,user_id) VALUES(?,?) ON CONFLICT DO NOTHING", [id, *user])?;
            end = offset + 1 + name.len();
        }
    }
    Ok(())
}

fn may_change(ctx: &Context<'_>, conversation: i64, removing_reaction: bool) -> Result<(), Error> {
    match can_send(ctx, conversation) {
        Err(Error::Rpc(-32020 | -32021, _)) => Ok(()),
        Err(Error::Rpc(-32015, _)) if removing_reaction => Ok(()),
        Err(Error::Rpc(-32006, _)) => Err(Error::Rpc(-32006, "Communication not allowed")),
        other => other,
    }
}

pub(super) fn update(ctx: &mut Context<'_>, p: &Value, deleting: bool) -> RpcResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Update {
        conversation: i64,
        message: i64,
        text: Option<String>,
    }
    let Update {
        conversation,
        message: id,
        text,
    } = parse(p)?;
    if conversation <= 0
        || id <= 0
        || deleting == text.is_some()
        || text.as_deref().is_some_and(|s| !valid_text(s))
    {
        return Err(Error::Invalid);
    }
    change(ctx, conversation, id, text.as_deref(), None)
}

pub(crate) fn change(
    ctx: &mut Context<'_>,
    conversation: i64,
    id: i64,
    text: Option<&str>,
    markdown: Option<bool>,
) -> RpcResult {
    let deleting = text.is_none();
    if !deleting {
        may_change(ctx, conversation, false)?;
    }
    let db = ctx.db;
    let body = text.unwrap_or_default();
    let changed = db.execute(
        "UPDATE messages AS m SET body=?4,archive_key=NULL,deleted=?5,markdown=coalesce(?7,markdown),
        caption=CASE WHEN ?5 THEN NULL ELSE caption END,
        edited_at=CASE WHEN ?5 THEN edited_at ELSE max(?6,coalesce(edited_at,0)+1) END,
        reaction_revision=reaction_revision+?5
        WHERE m.id=?1 AND m.conversation_id=?2 AND m.sender_id=?3 AND NOT m.deleted
        AND EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=?2 AND user_id=?3 AND m.id>visible_after)
        AND (?5 OR (m.content='message' AND m.forward_source IS NULL AND NOT EXISTS(SELECT 1 FROM message_attachments WHERE message_id=?1)))",
        params![id, conversation, ctx.user, body, deleting, now(), markdown],
    )? != 0;
    let mut cleared_pin = false;
    if changed {
        if deleting {
            db.execute("DELETE FROM message_reactions WHERE message_id=?", [id])?;
            cleared_pin = db.execute("UPDATE conversations SET pinned_message_id=NULL WHERE id=? AND pinned_message_id=?", [conversation, id])? != 0;
        }
        mentions(db, conversation, id, body)?;
    }
    let mut value = message(db, ctx.user, id)?;
    let already_deleted = deleting
        && value["deleted"] == true
        && value["from"] == ctx.user
        && value["conversation"] == conversation;
    if !changed && !already_deleted {
        return Err(UNAVAILABLE);
    }
    value["client_id"] = Value::Null;
    if changed {
        publish(ctx, "message_updated", conversation, id, value.clone())?;
    }
    if cleared_pin {
        ctx.changed(conversation)?;
    }
    Ok(value)
}

pub(super) fn react(ctx: &mut Context<'_>, p: &Value) -> RpcResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reaction {
        conversation: i64,
        message: i64,
        emoji: String,
    }
    let Reaction {
        conversation,
        message: id,
        emoji,
    } = parse(p)?;
    if id <= 0
        || conversation <= 0
        || !matches!(emoji.as_str(), "" | "👍" | "❤️" | "😂" | "😮" | "😢" | "🎉")
    {
        return Err(Error::Invalid);
    }
    let db = ctx.db;
    let previous = db
        .query_row(
            "SELECT coalesce(r.emoji,'') FROM messages m
        JOIN conversation_members own ON own.conversation_id=m.conversation_id
        LEFT JOIN message_reactions r ON r.message_id=m.id AND r.user_id=own.user_id
        WHERE m.id=? AND m.conversation_id=? AND own.user_id=? AND m.id>own.visible_after AND NOT m.deleted",
            [id, conversation, ctx.user],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .ok_or(UNAVAILABLE)?;
    may_change(ctx, conversation, emoji.is_empty())?;
    if previous != emoji {
        if emoji.is_empty() {
            db.execute(
                "DELETE FROM message_reactions WHERE message_id=? AND user_id=?",
                [id, ctx.user],
            )?;
        } else {
            db.execute(
                "INSERT INTO message_reactions(message_id,user_id,emoji) VALUES(?,?,?)
                ON CONFLICT(message_id,user_id) DO UPDATE SET emoji=excluded.emoji",
                params![id, ctx.user, emoji],
            )?;
        }
        db.execute(
            "UPDATE messages SET reaction_revision=reaction_revision+1 WHERE id=?",
            [id],
        )?;
    }
    let (reaction_revision, revision): (i64, i64) = db.query_row(
        "SELECT reaction_revision,revision FROM messages WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let reactions = reactions(db, &format!("[{id}]"))?
        .remove(&id)
        .unwrap_or_else(|| json!([]));
    let result = json!({"conversation":conversation,"message":id,"revision":revision,
        "reaction_revision":reaction_revision,"reactions":reactions});
    if previous != emoji {
        let users = audience(ctx, conversation, id)?;
        ctx.notify(
            users.into_iter().map(|(user, _)| user),
            "reaction",
            result.clone(),
        );
    }
    Ok(result)
}
