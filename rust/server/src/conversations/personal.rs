use super::{Id, UNAVAILABLE, valid_name};
use crate::{Context, Error, RpcResult, View, now};
use rusqlite::{OptionalExtension, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Draft {
    conversation: Id,
    text: String,
    #[serde(default)]
    reply_to: i64,
    #[serde(default)]
    markdown: bool,
    #[serde(default)]
    mention_all: bool,
    edited: Id,
}

fn draft_row(r: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"conversation":r.get::<_,i64>(0)?,"text":r.get::<_,String>(1)?,
        "reply_to":r.get::<_,i64>(2)?,"markdown":r.get::<_,bool>(3)?,
        "mention_all":r.get::<_,bool>(4)?,"edited":r.get::<_,i64>(5)?}),
    )
}

pub(super) fn save(ctx: &mut Context<'_>, draft: Draft) -> RpcResult {
    if draft.reply_to < 0 || draft.text.contains('\0') {
        return Err(Error::Invalid);
    }
    let user = ctx.user;
    let Id(c) = draft.conversation;
    let changed = ctx
        .db
        .prepare_cached(
            "INSERT INTO conversation_drafts(user_id,conversation_id,body,reply_to,markdown,mention_all,edited_at)
        SELECT ?1,?2,?3,
               CASE WHEN EXISTS(SELECT 1 FROM messages WHERE id=?4 AND conversation_id=?2 AND deleted=0 AND id>m.visible_after) THEN ?4 ELSE 0 END,
               ?5,?6,?7
          FROM conversation_members m WHERE m.conversation_id=?2 AND m.user_id=?1
        ON CONFLICT(user_id,conversation_id) DO UPDATE SET body=excluded.body,reply_to=excluded.reply_to,markdown=excluded.markdown,
               mention_all=excluded.mention_all,edited_at=excluded.edited_at
         WHERE excluded.edited_at>conversation_drafts.edited_at",
        )?
        .execute(params![user, c, draft.text, draft.reply_to, draft.markdown, draft.mention_all, draft.edited.0.min(now())])?;
    let stored = ctx
        .db
        .prepare_cached(
            "SELECT conversation_id,body,reply_to,markdown,mention_all,edited_at
        FROM conversation_drafts WHERE user_id=? AND conversation_id=?",
        )?
        .query_row([user, c], draft_row)
        .optional()?
        .ok_or(UNAVAILABLE)?;
    if changed != 0 {
        ctx.notify_all(user, "draft_changed", stored.clone());
    }
    Ok(stored)
}

pub(super) fn drafts(ctx: &View<'_>) -> RpcResult {
    let drafts = ctx
        .db
        .prepare_cached(
            "SELECT conversation_id,body,reply_to,markdown,mention_all,edited_at
        FROM conversation_drafts WHERE user_id=? ORDER BY conversation_id",
        )?
        .query_map([ctx.user], draft_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"drafts":drafts}))
}

fn view(
    ctx: &mut Context<'_>,
    c: i64,
    action: &str,
    through: Option<i64>,
    notification: Option<(i64, i64)>,
) {
    ctx.notify_all(
        ctx.user,
        "conversation_view",
        json!({"conversation":c,"action":action,
        "through":through,"level":notification.map(|n|n.0),"until":notification.map(|n|n.1)}),
    );
}

pub(super) enum Preference {
    Notification(i64, i64),
    Pin(bool),
    Mark(bool),
    Hide,
    Clear(i64),
}

pub(super) fn update(ctx: &mut Context<'_>, c: i64, pref: Preference) -> RpcResult {
    use Preference::*;
    let user = ctx.user;
    let db = ctx.db;
    let rows = match pref {
        Notification(level, until) => {
            if !(0..=2).contains(&level) || (until != 0 && (level != 2 || until <= now())) {
                return Err(Error::Invalid);
            }
            db.execute(
                "UPDATE conversation_members SET notification_level=?3,mute_until=?4
                WHERE conversation_id=?1 AND user_id=?2",
                [c, user, level, until],
            )?
        }
        Pin(pinned) => db.execute(
            "UPDATE conversation_members SET pinned=?3
                WHERE conversation_id=?1 AND user_id=?2",
            params![c, user, pinned],
        )?,
        Mark(marked) => db.execute(
            "UPDATE conversation_members SET unread_mark_message_id=CASE WHEN ?3 THEN
            (SELECT coalesce(max(id),0) FROM messages WHERE conversation_id=?1) END
            WHERE conversation_id=?1 AND user_id=?2",
            params![c, user, marked],
        )?,
        Hide => db.execute(
            "UPDATE conversation_members SET hidden_at=(SELECT activity FROM conversations WHERE id=?1)
            WHERE conversation_id=?1 AND user_id=?2",
            [c, user],
        )?,
        Clear(through) => {
            let floor: i64 = db
                .query_row(
                    "UPDATE conversation_members SET cleared_message_id=max(cleared_message_id,?3),
                    unread_mark_message_id=CASE WHEN unread_mark_message_id>?3 THEN unread_mark_message_id END
                WHERE conversation_id=?1 AND user_id=?2 AND (?3=0 OR EXISTS(SELECT 1 FROM messages WHERE id=?3 AND conversation_id=?1))
                RETURNING cleared_message_id",
                    [c, user, through],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(UNAVAILABLE)?;
            view(ctx, c, "clear", Some(floor), None);
            return Ok(json!({"through":floor}));
        }
    };
    if rows == 0 {
        return Err(UNAVAILABLE);
    }
    match pref {
        Notification(level, until) => view(ctx, c, "notifications", None, Some((level, until))),
        Hide => view(ctx, c, "hide", None, None),
        _ => view(ctx, c, "preferences", None, None),
    }
    Ok(if let Pin(pinned) = pref {
        json!({"pinned":pinned})
    } else {
        json!({"changed":true})
    })
}

pub(super) enum Folder {
    Create(String),
    Rename(i64, String),
    Delete(i64),
    Reorder(i64, bool),
    Move(i64, i64),
}

pub(super) fn folder(ctx: &mut Context<'_>, action: Folder) -> RpcResult {
    use Folder::*;
    let db = ctx.db;
    let u = ctx.user;
    if let Create(name) | Rename(_, name) = &action
        && (!valid_name(name) || name == "未分组" || name.chars().count() > 32)
    {
        return Err(Error::Invalid);
    }
    let conversation = if let Move(c, _) = action { c } else { 0 };
    let changed = match action {
        Create(name) => db.execute(
            "INSERT OR IGNORE INTO conversation_folders(owner_id,name,position)
           SELECT ?1,?2,coalesce(max(position),0)+1 FROM conversation_folders WHERE owner_id=?1",
            params![u, name],
        )?,
        Rename(folder, name) => db.execute("UPDATE OR IGNORE conversation_folders SET name=?3 WHERE owner_id=?1 AND id=?2", params![u, folder, name])?,
        Delete(folder) => db.execute("DELETE FROM conversation_folders WHERE owner_id=?1 AND id=?2", [u, folder])?,
        Reorder(folder, up) => db.execute(
            "WITH ordered AS MATERIALIZED (
            SELECT id,position,CASE WHEN ?3 THEN lag(position) OVER w ELSE lead(position) OVER w END AS neighbor
            FROM conversation_folders WHERE owner_id=?1 WINDOW w AS (ORDER BY position,id)
        ), pair AS MATERIALIZED (SELECT position,neighbor FROM ordered WHERE id=?2 AND neighbor IS NOT NULL)
        UPDATE conversation_folders SET position=CASE WHEN id=?2 THEN (SELECT neighbor FROM pair) ELSE (SELECT position FROM pair) END
        WHERE owner_id=?1 AND position IN (SELECT position FROM pair UNION ALL SELECT neighbor FROM pair)",
            params![u, folder, up],
        )?,
        Move(c, folder) => db.execute(
            "UPDATE conversation_members SET folder_id=nullif(?2,0) WHERE user_id=?1 AND conversation_id=?3
            AND (?2=0 OR EXISTS(SELECT 1 FROM conversation_folders WHERE owner_id=?1 AND id=?2))",
            [u, folder, c],
        )?,
    };
    if changed == 0 {
        return Err(Error::Rpc(-32006, "Folder or conversation unavailable"));
    }
    view(ctx, conversation, "folders", None, None);
    Ok(json!({"changed":true}))
}

fn receipt(ctx: &mut Context<'_>, c: i64, m: i64) -> Result<(), Error> {
    let audience = ctx
        .db
        .prepare_cached(
            "SELECT user_id FROM conversation_members
        WHERE conversation_id=?1 AND visible_after<?2
          AND (user_id=?3 OR (SELECT kind FROM conversations WHERE id=?1)<>'channel') ORDER BY user_id",
        )?
        .query_map([c, m, ctx.user], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for user in audience {
        ctx.notify(
            user,
            "read",
            json!({"conversation":c,"user":ctx.user,"message":m}),
        );
    }
    Ok(())
}

pub(super) fn read(ctx: &mut Context<'_>, c: i64, m: i64) -> RpcResult {
    let prev: i64 = ctx
        .db
        .prepare_cached(
            "SELECT last_read_message_id FROM conversation_members
        WHERE conversation_id=?1 AND user_id=?2 AND ?3>visible_after
        AND EXISTS(SELECT 1 FROM messages WHERE conversation_id=?1 AND id=?3)",
        )?
        .query_row([c, ctx.user, m], |r| r.get(0))
        .optional()?
        .ok_or(Error::Invalid)?;
    if m > prev {
        ctx.db
            .prepare_cached(
                "UPDATE conversation_members SET last_read_message_id=?3
            WHERE conversation_id=?1 AND user_id=?2",
            )?
            .execute([c, ctx.user, m])?;
        receipt(ctx, c, m)?;
    }
    Ok(json!({"message":m.max(prev)}))
}

pub(super) fn bulk_read(
    ctx: &mut Context<'_>,
    conversation: Option<i64>,
    folder: Option<i64>,
) -> RpcResult {
    if (conversation.is_some() && folder.is_some()) || folder.is_some_and(|f| f < 0) {
        return Err(Error::Invalid);
    }
    let targets = ctx
        .db
        .prepare_cached(
            "WITH targets AS MATERIALIZED (
        SELECT conversation_id,last_read_message_id,unread_mark_message_id,coalesce(
            (SELECT max(m.id) FROM messages m WHERE m.conversation_id=own.conversation_id AND m.id>own.visible_after AND m.deleted=0),0) AS tail
        FROM listed_conversation_members own WHERE user_id=?1 AND (?2 IS NULL OR conversation_id=?2)
            AND (?3 IS NULL OR coalesce(folder_id,0)=?3)
        ) SELECT conversation_id,tail,tail>last_read_message_id FROM targets
        WHERE tail>last_read_message_id OR unread_mark_message_id IS NOT NULL",
        )?
        .query_map(params![ctx.user, conversation, folder], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, bool>(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    if targets.is_empty() {
        return Ok(json!({"changed":false}));
    }
    view(ctx, conversation.unwrap_or(0), "read", None, None);
    for (c, tail, advanced) in targets {
        ctx.db
            .prepare_cached(
                "UPDATE conversation_members SET last_read_message_id=max(last_read_message_id,?3),
           unread_mark_message_id=NULL WHERE conversation_id=?1 AND user_id=?2",
            )?
            .execute([c, ctx.user, tail])?;
        if advanced {
            receipt(ctx, c, tail)?;
        }
    }
    Ok(json!({"changed":true}))
}
