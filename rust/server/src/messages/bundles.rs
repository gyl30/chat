use super::{NO_CONVERSATION, parse, voice};
use crate::{Context, Error, RpcResult, View};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) fn save(ctx: &mut Context<'_>, parent: i64, ids: &[i64]) -> Result<(), Error> {
    let mut insert = ctx.db.prepare_cached(
        "INSERT INTO bundle_items(parent,position,author,created,body,markdown,object_key,caption)
            SELECT ?1,?2,coalesce(nullif(u.nickname,''),u.username),m.created_at,m.body,m.markdown,ref.object_key,
                   CASE WHEN ref.object_key IS NULL THEN NULL ELSE m.caption END
            FROM readable_messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
            JOIN users u ON u.id=coalesce(m.original_sender,m.sender_id)
            LEFT JOIN message_attachments ref ON ref.message_id=m.id
            WHERE m.id=?3 AND own.user_id=?4 AND m.id>own.visible_after AND NOT m.deleted AND m.content='message'
              AND m.conversation_id=(SELECT conversation_id FROM messages WHERE id=?5)",
    )?;
    for (index, id) in ids.iter().enumerate() {
        if insert.execute(params![parent, index as i64 + 1, id, ctx.user, ids[0]])? == 0 {
            return Err(NO_CONVERSATION);
        }
    }
    // 触发器只在 caption 等列被赋值时按新的正文重建索引。
    ctx.db.execute(
        "UPDATE messages SET body='聊天记录'||char(10)||(SELECT group_concat(line,char(10)) FROM
            (SELECT author||'：'||CASE WHEN f.duration_ms IS NOT NULL THEN printf('[语音] %d:%02d',max(1,f.duration_ms/1000)/60,max(1,f.duration_ms/1000)%60)
                                      WHEN b.object_key IS NULL THEN substr(b.body,1,64)
                                      ELSE '[文件] '||substr(coalesce(b.caption,b.body),1,64) END AS line
             FROM bundle_items b LEFT JOIN files f ON f.object_key=b.object_key
             WHERE b.parent=?1 ORDER BY b.position LIMIT 3))||char(10)||'共 '||?2||' 条聊天记录',caption=NULL WHERE id=?1",
        params![parent, ids.len() as i64],
    )?;
    Ok(())
}

pub(super) fn page(ctx: &View<'_>, p: &Value) -> RpcResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Page {
        conversation: i64,
        message: i64,
        after: Option<i64>,
    }
    let Page {
        conversation,
        message,
        after,
    } = parse(p)?;
    let after = after.unwrap_or(0);
    if conversation <= 0 || message <= 0 || after < 0 {
        return Err(Error::Invalid);
    }
    if !ctx
        .db
        .prepare_cached(
            "SELECT 1 FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
        WHERE own.user_id=? AND m.conversation_id=? AND m.id=? AND m.id>own.visible_after AND NOT m.deleted AND m.content='bundle'",
        )?
        .exists([ctx.user, conversation, message])?
    {
        return Err(Error::Rpc(-32006, "Message unavailable"));
    }
    let mut stmt = ctx.db.prepare_cached(
        "SELECT b.position,b.created,b.author,b.body,b.markdown,coalesce(f.filename,''),coalesce(f.media_type,''),f.size,coalesce(b.caption,''),
              f.duration_ms,lower(hex(f.waveform))
       FROM bundle_items b LEFT JOIN files f ON f.object_key=b.object_key WHERE b.parent=? AND b.position>? ORDER BY b.position LIMIT 11",
    )?;
    let mut rows = stmt.query([message, after])?;
    let mut items = Vec::<Value>::new();
    let mut bytes = 0;
    let mut next = json!(0);
    while let Some(r) = rows.next()? {
        let item = json!({
            "position":r.get::<_,i64>(0)?,"created":r.get::<_,i64>(1)?,"author":r.get::<_,String>(2)?,
            "body":r.get::<_,String>(3)?,"markdown":r.get::<_,bool>(4)?,"filename":r.get::<_,String>(5)?,
            "media_type":r.get::<_,String>(6)?,"size":r.get::<_,Option<i64>>(7)?,
            "caption":r.get::<_,String>(8)?,"voice":voice(r, 9)?
        });
        bytes += serde_json::to_vec(&item)?.len();
        if let Some(last) = items.last()
            && (items.len() == 10 || bytes > 256 * 1024)
        {
            next = last["position"].clone();
            break;
        }
        bytes += 1;
        items.push(item);
    }
    Ok(json!({"items":items,"next":next}))
}
