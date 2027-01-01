use super::{NO_CONVERSATION, UNAVAILABLE, messages, parse};
use crate::{
    Context, Error, RpcResult, View, now,
    storage::{page_ceiling, search_tokens},
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Category {
    #[default]
    All,
    Images,
    Files,
    Links,
}

impl Category {
    fn condition(&self) -> &'static str {
        match self {
            Self::All => "1",
            Self::Images => {
                "EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id AND kind='image')"
            }
            Self::Files => {
                "EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id AND kind='file')"
            }
            Self::Links => "(m.body LIKE '%http://%' OR m.body LIKE '%https://%')",
        }
    }
}

fn text_condition(query: Option<&str>) -> &'static str {
    match query {
        None => "1",
        Some(text) if chat_protocol::literal_query(text) => {
            "(instr(m.body,?2) OR instr(m.caption,?2))"
        }
        Some(_) => {
            "(instr(chat_lower(m.body),chat_lower(?2)) OR instr(chat_lower(m.caption),chat_lower(?2)))"
        }
    }
}

/// 全文索引的查询条件。不足两个字符时没有可用的检索词，只能逐条比较。
fn index_query(
    ctx: &View<'_>,
    text: Option<&str>,
    conversation: Option<i64>,
) -> Result<Option<String>, Error> {
    let Some(text) = text else {
        return Ok(None);
    };
    let tokens = search_tokens(text, 64, "\" AND \"");
    if tokens.is_empty() {
        return Ok(None);
    }
    let query = format!("\"{tokens}\"");
    let mut stmt = ctx
        .db
        .prepare_cached(include_str!("../../../../common/sql/search_scope.sql"))?;
    Ok(Some(stmt.query_row(
        params![ctx.user, query, conversation],
        |row| row.get(0),
    )?))
}

fn invalid_query(s: &str) -> bool {
    s.is_empty() || s.len() > 1024 || s.contains('\0')
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    conversation: i64,
    before: Option<i64>,
    after: Option<i64>,
    around: Option<i64>,
    query: Option<String>,
    category: Option<Category>,
    capture_unread: Option<bool>,
    limit: Option<usize>,
    since: Option<i64>,
    thread: Option<i64>,
}

impl Page {
    fn validate(&self, searching: bool) -> Result<(), Error> {
        let filtered = self.category.is_some();
        if self.conversation <= 0
            || self.thread.is_some_and(|v| {
                v <= 0
                    || searching
                    || filtered
                    || self.after.is_some()
                    || self.around.is_some()
                    || self.since.is_some()
                    || self.capture_unread == Some(true)
            })
            || self.before.is_some_and(|v| v <= 0)
            || self
                .after
                .is_some_and(|v| v < 0 || self.before.is_some() || filtered || searching)
            || self.around.is_some_and(|v| {
                v <= 0 || self.before.is_some() || self.after.is_some() || searching || filtered
            })
            || (self.capture_unread == Some(true)
                && (searching
                    || self.before.is_some()
                    || self.after.is_some()
                    || self.around.is_some()
                    || filtered))
            || self
                .query
                .as_deref()
                .is_some_and(|s| invalid_query(s) || !(searching || filtered))
            || (searching && (self.query.is_none() || filtered))
            || self
                .limit
                .is_some_and(|n| !filtered || !(1..=50).contains(&n))
            || self.since.is_some_and(|v| {
                v < 0
                    || searching
                    || filtered
                    || self.before.is_some()
                    || self.after.is_some()
                    || self.around.is_some()
            })
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

/// 索引只使用第一个下限，与部分索引对应的条件必须放在后面，否则会读完整个会话的变化。
pub(super) const CHANGES: &str = "SELECT id FROM messages
    WHERE conversation_id=? AND revision>? AND revision>0 AND id>? LIMIT ?";

/// 只读取 since 之后变化的消息，变化过多或无法比较时返回 None，由最新一页代替。
fn changes(
    db: &Connection,
    conversation: i64,
    visible_after: i64,
    since: i64,
    revision: i64,
) -> Result<Option<Vec<i64>>, Error> {
    const LIMIT: usize = 100;
    if since == 0 || since > revision {
        return Ok(None);
    }
    let ids = db
        .prepare_cached(CHANGES)?
        .query_map(
            [conversation, since, visible_after, LIMIT as i64 + 1],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok((ids.len() <= LIMIT).then_some(ids))
}

enum Range {
    Older,
    Newer,
    From,
}

pub(super) fn page(ctx: &View<'_>, p: &Value, searching: bool) -> RpcResult {
    let page: Page = parse(p)?;
    page.validate(searching)?;
    let db = ctx.db;
    let conversation = page.conversation;
    let (visible_after, hidden, read) = db
        .prepare_cached(
            "SELECT own.visible_after,coalesce(own.hidden_at>=c.activity,0),own.last_read_message_id
         FROM conversation_members own JOIN conversations c ON c.id=own.conversation_id
         WHERE c.id=?1 AND own.user_id=?2 AND (?3 IS NULL OR (?3>own.visible_after AND
         EXISTS(SELECT 1 FROM messages WHERE id=?3 AND conversation_id=?1 AND NOT deleted)))",
        )?
        .query_row(
            params![conversation, ctx.user, page.around],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?, r.get::<_, i64>(2)?)),
        )
        .optional()?
        .ok_or(NO_CONVERSATION)?;
    let positions = db
        .prepare_cached(
            "SELECT user_id,CASE WHEN last_read_message_id>? THEN last_read_message_id ELSE 0 END
         FROM conversation_members WHERE conversation_id=?2
            AND (user_id=?3 OR (SELECT kind FROM conversations WHERE id=?2)<>'channel') ORDER BY user_id",
        )?
        .query_map([visible_after, conversation, ctx.user], |r| {
            Ok(json!({"user":r.get::<_,i64>(0)?,"message":r.get::<_,i64>(1)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let first_unread = if page.capture_unread == Some(true) {
        db.prepare_cached("SELECT id FROM messages WHERE conversation_id=? AND id>? AND NOT deleted AND sender_id<>? ORDER BY id LIMIT 1")?.query_row([conversation, read.max(visible_after), ctx.user], |r| {
            r.get::<_, i64>(0)
        })
        .optional()?
    } else {
        None
    };
    let around = page
        .around
        .or(first_unread.filter(|_| page.since.is_none()));
    let mut ids = Vec::new();
    let matches = text_condition(page.query.as_deref());
    let index = index_query(ctx, page.query.as_deref(), Some(conversation))?;
    let (source, id, candidates) = if index.is_some() {
        (
            "message_index CROSS JOIN readable_messages m ON m.id=message_index.rowid",
            "message_index.rowid",
            "message_index MATCH ?7",
        )
    } else {
        ("readable_messages m", "m.id", "?7 IS NULL")
    };
    let mut fetch = |range: Range, cursor: i64, limit: usize| -> Result<bool, Error> {
        let order = match range {
            Range::Older => format!("{id}<=?4 ORDER BY {id} DESC"),
            Range::Newer => format!("{id}>?4 ORDER BY {id}"),
            Range::From => format!("{id}>=?4 ORDER BY {id}"),
        };
        let condition = page.category.as_ref().unwrap_or(&Category::All).condition();
        let sql = format!(
            "SELECT m.id FROM {source} WHERE {candidates} AND m.conversation_id=?1 AND m.id>?3
            AND {matches} AND {condition} AND (?6 OR NOT m.deleted) AND {order} LIMIT ?5"
        );
        let mut batch = db
            .prepare_cached(&sql)?
            .query_map(
                params![
                    conversation,
                    page.query.as_deref().unwrap_or(""),
                    visible_after,
                    cursor,
                    limit as i64 + 1,
                    !searching && page.category.is_none(),
                    index
                ],
                |r| r.get::<_, i64>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = batch.len() > limit;
        batch.truncate(limit);
        if matches!(range, Range::Older) {
            batch.reverse();
        }
        ids.extend(batch);
        Ok(more)
    };
    let revision = page
        .since
        .map(|_| {
            db.query_row("SELECT revision FROM sync_state", [], |r| {
                r.get::<_, i64>(0)
            })
        })
        .transpose()?;
    let changed = match page.since.zip(revision) {
        Some((since, revision)) => changes(db, conversation, visible_after, since, revision)?,
        None => None,
    };
    let reset = changed.is_none();
    let (has_more, has_newer) = if let Some(anchor) = page.thread {
        ids = db
            .prepare_cached(include_str!("../../../../common/sql/message_thread.sql"))?
            .query_map(
                params![ctx.user, conversation, anchor, page.before, 51],
                |row| row.get(0),
            )?
            .collect::<rusqlite::Result<_>>()?;
        let more = ids.len() > 50;
        ids.truncate(50);
        ids.reverse();
        (more, false)
    } else if let Some(changed) = changed {
        ids = changed;
        (false, false)
    } else if let Some(anchor) = around {
        (
            fetch(Range::Older, page_ceiling(Some(anchor)), 20)?,
            fetch(Range::From, anchor, 21)?,
        )
    } else if let Some(after) = page.after {
        let more = fetch(Range::Newer, after, 50)?;
        (more, more)
    } else {
        (
            fetch(
                Range::Older,
                page_ceiling(page.before),
                page.limit.unwrap_or(50),
            )?,
            false,
        )
    };
    let messages = messages(db, ctx.user, &ids)?;
    if messages.len() != ids.len() {
        return Err(UNAVAILABLE);
    }
    let mut result = json!({"has_more":has_more,"has_newer":has_newer,
        "visible_after":visible_after,"hidden":hidden,"first_unread":first_unread});
    // json! 会把变量整个复制一遍，较大的数组直接移入。
    result["messages"] = messages.into();
    result["read_positions"] = positions.into();
    if let Some(revision) = revision {
        result["revision"] = revision.into();
        result["reset"] = reset.into();
    }
    Ok(result)
}

const TITLE: &str = "coalesce(c.title,nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=peer.id),''),nullif(peer.nickname,''),peer.username)";
const PEER: &str = "LEFT JOIN users peer ON peer.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END";

pub(super) fn scopes(ctx: &View<'_>) -> RpcResult {
    let sql = format!(
        "SELECT c.id,{TITLE} FROM conversation_members own JOIN conversations c ON c.id=own.conversation_id
        {PEER} WHERE own.user_id=?1 ORDER BY c.activity DESC,c.id DESC"
    );
    let result = ctx
        .db
        .prepare_cached(&sql)?
        .query_map([ctx.user], |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Value::Array(result))
}

const HIT: &str = "m.id,m.conversation_id,m.sender_id,m.created_at,
    coalesce(nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=u.id),''),nullif(u.nickname,''),u.username),
    CASE WHEN m.caption IS NOT NULL AND ?2<>'' AND NOT instr(chat_lower(m.body),chat_lower(?2))
        THEN substr(m.caption,max(1,instr(chat_lower(m.caption),chat_lower(?2))-32),160)
        ELSE substr(m.body,max(1,instr(chat_lower(m.body),chat_lower(?2))-32),160) END";

fn hit(r: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(match r.get::<_, Option<i64>>(0)? {
        Some(id) => json!({"id":id,"conversation":r.get::<_,i64>(1)?,"from":r.get::<_,i64>(2)?,
            "timestamp":r.get::<_,i64>(3)?,"username":r.get::<_,String>(4)?,
            "snippet":r.get::<_,String>(5)?,"title":r.get::<_,String>(6)?}),
        None => Value::Null,
    })
}

fn paginated(field: &str, mut rows: Vec<Value>) -> Value {
    let more = rows.len() > 50;
    rows.truncate(50);
    let cursor = more.then(|| rows[49]["id"].clone());
    json!({(field):rows,"next_before":cursor})
}

pub(super) fn search(ctx: &View<'_>, p: &Value) -> RpcResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Search {
        query: Option<String>,
        before: Option<i64>,
        conversation: Option<i64>,
        category: Option<Category>,
        sender: Option<i64>,
        start: Option<i64>,
        end: Option<i64>,
        mentions_me: Option<bool>,
    }
    let s: Search = parse(p)?;
    let category = s.category.unwrap_or_default();
    let mentions = s.mentions_me.unwrap_or(false);
    if s.query.as_deref().is_some_and(invalid_query)
        || [s.before, s.conversation, s.sender]
            .into_iter()
            .flatten()
            .any(|id| id <= 0)
        || s.start.zip(s.end).is_some_and(|(a, b)| a >= b)
        || (s.query.is_none()
            && s.conversation.is_none()
            && category == Category::All
            && s.sender.is_none()
            && s.start.is_none()
            && s.end.is_none()
            && !mentions)
    {
        return Err(Error::Invalid);
    }
    let condition = category.condition();
    let matches = text_condition(s.query.as_deref());
    let mut upper = page_ceiling(s.before);
    let query = s.query.as_deref().unwrap_or_default();
    let mut rows = Vec::new();
    // 全局搜索先按编号倒序读取最近一小段。命中不足时从全文索引或各会话索引继续，
    // 避免只有少量会话可见的用户扫描整个消息库。
    let recent = if s.conversation.is_none() && !mentions {
        ctx.db
            .prepare_cached("SELECT coalesce(max(id),0) FROM messages WHERE id<=?")?
            .query_row([upper], |row| row.get::<_, i64>(0))?
            .saturating_sub(512)
            .max(0)
    } else {
        0
    };
    for lower in [recent, 0] {
        let index = if lower == 0 {
            index_query(ctx, s.query.as_deref(), s.conversation)?
        } else {
            None
        };
        let (source, id, candidates) = if index.is_some() {
            (
                "message_index CROSS JOIN readable_messages m ON m.id=message_index.rowid
                CROSS JOIN conversation_members own",
                "message_index.rowid",
                "message_index MATCH ?11",
            )
        } else if lower > 0 {
            (
                "readable_messages m CROSS JOIN conversation_members own",
                "m.id",
                "?11 IS NULL",
            )
        } else {
            (
                "conversation_members own CROSS JOIN readable_messages m",
                "m.id",
                "?11 IS NULL",
            )
        };
        let scope = if s.conversation.is_some() {
            "AND own.conversation_id=?4"
        } else {
            ""
        };
        // WHERE 提供索引范围，CASE 保证不会提前读取不可见消息的归档正文。
        let sql = format!(
            "WITH hits AS MATERIALIZED (
                SELECT m.id FROM {source}
                WHERE {candidates} AND own.user_id=?1 AND own.conversation_id=m.conversation_id {scope}
                AND m.id>own.visible_after AND {id}<=?3 AND {id}>?9 AND NOT m.deleted
                AND (?5 IS NULL OR m.sender_id=?5) AND (?6 IS NULL OR m.created_at>=?6) AND (?7 IS NULL OR m.created_at<?7)
                AND (NOT ?8 OR (m.mention_all AND m.sender_id<>?1) OR EXISTS(SELECT 1 FROM message_mentions WHERE user_id=?1 AND message_id=m.id))
                AND CASE WHEN m.id>own.visible_after THEN {condition} AND {matches} ELSE 0 END
                ORDER BY {id} DESC LIMIT ?10
            )
            SELECT {HIT},{TITLE} FROM hits JOIN readable_messages m ON m.id=hits.id
            JOIN conversations c ON c.id=m.conversation_id JOIN users u ON u.id=m.sender_id {PEER}
            ORDER BY hits.id DESC"
        );
        let mut statement = ctx.db.prepare_cached(&sql)?;
        let batch = statement.query_map(
            params![
                ctx.user,
                query,
                upper,
                s.conversation,
                s.sender,
                s.start,
                s.end,
                mentions,
                lower,
                51 - rows.len() as i64,
                index
            ],
            hit,
        )?;
        for row in batch {
            rows.push(row?);
        }
        if lower == 0 || rows.len() == 51 {
            break;
        }
        upper = lower;
    }
    Ok(paginated("messages", rows))
}

pub(super) fn bookmarks(ctx: &View<'_>, p: &Value) -> RpcResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct List {
        query: Option<String>,
        before: Option<i64>,
    }
    let List { query, before } = parse(p)?;
    if query.as_deref().is_some_and(invalid_query) || before.is_some_and(|v| v <= 0) {
        return Err(Error::Invalid);
    }
    let matches = text_condition(query.as_deref());
    let sql = format!(
        "SELECT {HIT},{TITLE},b.id,b.message_id,b.created_at,coalesce(a.media_type,'')
        FROM message_bookmarks b
        LEFT JOIN messages hot ON hot.id=b.message_id AND NOT hot.deleted
        LEFT JOIN conversation_members own ON own.conversation_id=hot.conversation_id AND own.user_id=?1 AND hot.id>own.visible_after
        LEFT JOIN readable_messages m ON m.id=hot.id AND own.user_id IS NOT NULL
        LEFT JOIN conversations c ON c.id=m.conversation_id LEFT JOIN users u ON u.id=m.sender_id {PEER}
        LEFT JOIN message_attachments ref ON ref.message_id=m.id LEFT JOIN files a ON a.object_key=ref.object_key
        WHERE b.user_id=?1 AND b.id<=?3 AND (?2='' OR (m.id IS NOT NULL AND {matches})) ORDER BY b.id DESC LIMIT 51"
    );
    let rows = ctx
        .db
        .prepare_cached(&sql)?
        .query_map(params![ctx.user, query.unwrap_or_default(), page_ceiling(before)], |r| {
            Ok(json!({"id":r.get::<_,i64>(7)?,"message":r.get::<_,i64>(8)?,"created_at":r.get::<_,i64>(9)?,
            "source":hit(r)?,"attachment_type":r.get::<_,String>(10)?}))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(paginated("bookmarks", rows))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bookmark {
    message: i64,
    bookmarked: Option<bool>,
}

impl Bookmark {
    fn parse(p: &Value) -> Result<Self, Error> {
        let bookmark: Self = parse(p)?;
        if bookmark.message <= 0 {
            return Err(Error::Invalid);
        }
        Ok(bookmark)
    }

    fn exists(&self, ctx: &View<'_>) -> Result<bool, Error> {
        Ok(ctx.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM message_bookmarks WHERE user_id=? AND message_id=?)",
            [ctx.user, self.message],
            |r| r.get(0),
        )?)
    }
}

pub(super) fn bookmark(ctx: &View<'_>, p: &Value) -> RpcResult {
    let bookmark = Bookmark::parse(p)?;
    if bookmark.bookmarked.is_some() {
        return Err(Error::Invalid);
    }
    Ok(json!({"message":bookmark.message,"bookmarked":bookmark.exists(ctx)?}))
}

pub(super) fn set_bookmark(ctx: &mut Context<'_>, p: &Value) -> RpcResult {
    let bookmark = Bookmark::parse(p)?;
    let value = bookmark.bookmarked.ok_or(Error::Invalid)?;
    let message = bookmark.message;
    let db = ctx.db;
    let keys = [ctx.user, message];
    let current = bookmark.exists(ctx)?;
    if value {
        let visible = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
            WHERE own.user_id=? AND m.id=? AND m.id>own.visible_after AND NOT m.deleted)",
            keys,
            |r| r.get::<_, bool>(0),
        )?;
        if !visible {
            return Err(UNAVAILABLE);
        }
        if !current {
            db.execute(
                "INSERT INTO message_bookmarks(user_id,message_id,created_at) VALUES(?,?,?)",
                [ctx.user, message, now()],
            )?;
        }
    } else if current {
        db.execute(
            "DELETE FROM message_bookmarks WHERE user_id=? AND message_id=?",
            keys,
        )?;
    }
    if current != value {
        ctx.notify_all(
            [ctx.user],
            "message_bookmark_changed",
            json!({"message":message}),
        );
    }
    Ok(json!({"message":message,"bookmarked":value}))
}
