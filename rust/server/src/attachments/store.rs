use super::{Command, Next, Publish, Start, UNAVAILABLE, Voice, objects};
use crate::{Context, Error, RpcResult, View, conversations::can_send, messages, now};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

pub(super) const RETENTION: i64 = 15 * 24 * 60 * 60 * 1000;
const PART_SIZE: i64 = 16 * 1024 * 1024;

pub(super) struct Part {
    pub number: u16,
    pub offset: i64,
    pub length: i64,
    pub etag: String,
}

pub(super) struct Upload {
    pub id: i64,
    pub client_id: i64,
    pub conversation: i64,
    pub size: i64,
    pub part_size: i64,
    pub filename: String,
    pub media_type: String,
    pub checksum: String,
    pub key: String,
    pub multipart: String,
    pub paused: bool,
    pub voice: Option<Voice>,
    pub parts: Vec<Part>,
}

impl Upload {
    pub fn next(&self) -> Option<&Part> {
        self.parts.iter().find(|p| p.etag.is_empty())
    }

    pub fn active(&self, ctx: &Context<'_>) -> Result<(), Error> {
        let current = ctx
            .db
            .prepare_cached(
                "SELECT 1 FROM attachment_uploads
            WHERE id=? AND user_id=? AND device=? AND multipart=? AND state='active'",
            )?
            .exists(params![self.id, ctx.user, ctx.device, self.multipart])?;
        if !current {
            return Err(UNAVAILABLE);
        }
        can_send(ctx, self.conversation)
    }

    pub fn finish(&self, ctx: &mut Context<'_>, finish: Publish) -> RpcResult {
        self.active(ctx)?;
        let registered = ctx.db.execute(
            "INSERT INTO files(object_key,uploader_id,upload_client_id,filename,media_type,size,checksum,created_at,duration_ms,waveform)
             SELECT u.object_key,u.user_id,u.client_id,u.filename,u.media_type,u.size,u.checksum,?2,u.duration_ms,u.waveform
             FROM attachment_uploads u JOIN attachment_cleanup c ON c.object_key=u.object_key AND c.reserved_at>0
             WHERE u.id=?1 AND u.state='active'",
            [self.id, now()],
        )?;
        if registered == 0 {
            return Err(UNAVAILABLE);
        }
        ctx.db
            .execute("DELETE FROM attachment_uploads WHERE id=?", [self.id])?;
        messages::attachment(
            ctx,
            self.conversation,
            self.client_id,
            &self.key,
            finish.reply_to,
            finish.caption.as_deref(),
        )
    }
}

fn read(ctx: &Context<'_>, client_id: i64) -> Result<Option<Upload>, Error> {
    let upload = ctx
        .db
        .prepare_cached(
            "SELECT id,conversation,filename,media_type,size,checksum,object_key,multipart,part_size,
        state='paused',duration_ms,lower(hex(waveform)) FROM attachment_uploads
        WHERE user_id=? AND device=? AND client_id=? AND touched>? AND state<>'discarding'",
        )?
        .query_row(params![ctx.user, ctx.device, client_id, now() - RETENTION], |r| {
            let voice = match r.get::<_, Option<i64>>(10)? {
                Some(duration_ms) => Some(Voice { duration_ms, waveform: r.get(11)? }),
                None => None,
            };
            Ok(Upload {
                id: r.get(0)?,
                client_id,
                conversation: r.get(1)?,
                filename: r.get(2)?,
                media_type: r.get(3)?,
                size: r.get(4)?,
                checksum: r.get(5)?,
                key: r.get(6)?,
                multipart: r.get(7)?,
                part_size: r.get(8)?,
                paused: r.get(9)?,
                voice,
                parts: vec![],
            })
        })
        .optional()?;
    let Some(mut t) = upload else { return Ok(None) };
    t.parts = ctx
        .db
        .prepare_cached("SELECT number,offset,length,coalesce(etag,'') FROM attachment_parts WHERE upload=? ORDER BY number")?
        .query_map([t.id], |r| {
            Ok(Part {
                number: r.get(0)?,
                offset: r.get(1)?,
                length: r.get(2)?,
                etag: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    if t.parts.is_empty()
        || t.parts.len() > 256
        || t.parts
            .iter()
            .enumerate()
            .any(|(i, p)| usize::from(p.number) != i + 1)
    {
        return Err(Error::Server);
    }
    Ok(Some(t))
}

fn sent(
    ctx: &Context<'_>,
    client_id: i64,
    conversation: Option<i64>,
) -> Result<Option<Value>, Error> {
    let row = ctx
        .db
        .prepare_cached(
            "SELECT m.id,m.conversation_id,m.deleted OR EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id),
        own.visible_after FROM messages m LEFT JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1
        WHERE m.sender_id=?1 AND m.client_id=?2",
        )?
        .query_row([ctx.user, client_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, bool>(2)?, r.get::<_, Option<i64>>(3)?)))
        .optional()?;
    let Some((id, room, attachment, watermark)) = row else {
        return Ok(None);
    };
    if let Some(c) = conversation {
        if c != room || !attachment {
            return Err(Error::Invalid);
        }
        if watermark.is_none() {
            return Err(Error::Rpc(-32006, "Conversation unavailable"));
        }
    }
    if !attachment || watermark.is_none() {
        return Ok(None);
    }
    if watermark.is_some_and(|w| id <= w) {
        return Ok(Some(
            json!({"id":id,"conversation":room,"from":ctx.user,"client_id":client_id,"hidden":true}),
        ));
    }
    Ok(Some(messages::message(ctx.db, ctx.user, id)?))
}

fn begin(ctx: &Context<'_>, input: &Start) -> Result<(), Error> {
    can_send(ctx, input.conversation)?;
    objects()?;
    let timestamp = now();
    let created = ctx.db.execute(
        "INSERT INTO attachment_uploads(user_id,device,client_id,conversation,filename,media_type,size,checksum,part_size,state,created_at,touched,duration_ms,waveform)
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,'active',?10,?10,?11,unhex(?12)
         WHERE NOT EXISTS(SELECT 1 FROM files WHERE uploader_id=?1 AND upload_client_id=?3)
         ON CONFLICT(user_id,client_id) DO NOTHING",
        params![
            ctx.user,
            ctx.device,
            input.client_id,
            input.conversation,
            input.filename,
            input.media_type,
            input.size,
            input.checksum,
            PART_SIZE,
            timestamp,
            input.voice.as_ref().map(|v| v.duration_ms),
            input.voice.as_ref().map(|v| &v.waveform)
        ],
    )?;
    if created != 0 {
        let id = ctx.db.last_insert_rowid();
        ctx.db.execute(
            "WITH RECURSIVE parts(n,off) AS (VALUES(1,0) UNION ALL SELECT n+1,off+?2 FROM parts WHERE off+?2<?3)
            INSERT INTO attachment_parts(upload,number,offset,length) SELECT ?1,n,off,min(?2,?3-off) FROM parts",
            [id, PART_SIZE, input.size],
        )?;
        ctx.db.execute("INSERT INTO attachment_cleanup(object_key,reserved_at) SELECT object_key,created_at FROM attachment_uploads WHERE id=?", [id])?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Download {
    conversation: i64,
    message: i64,
    item: Option<i64>,
}

pub(super) fn download(ctx: &View<'_>, target: Download) -> RpcResult {
    let Download {
        conversation,
        message,
        item,
    } = target;
    if conversation <= 0 || message <= 0 || item.is_some_and(|v| !(1..=50).contains(&v)) {
        return Err(Error::Invalid);
    }
    let (key, size, checksum) = ctx
        .db
        .prepare_cached(
            "SELECT f.object_key,f.size,f.checksum FROM messages m
         JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1
         JOIN files f ON f.object_key=CASE WHEN ?4 IS NULL THEN (SELECT object_key FROM message_attachments WHERE message_id=m.id)
             ELSE (SELECT object_key FROM bundle_items WHERE parent=m.id AND position=?4) END
         WHERE m.conversation_id=?2 AND m.id=?3 AND m.id>own.visible_after AND NOT m.deleted",
        )?
        .query_row(params![ctx.user, conversation, message, item], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))
        .optional()?
        .ok_or(Error::Rpc(-32007, "Attachment unavailable"))?;
    Ok(json!({"url":objects()?.download(&key),"checksum":checksum,"size":size}))
}

fn prepare_finish(ctx: &Context<'_>, finish: Publish) -> Result<Next, Error> {
    const INCOMPLETE: Error = Error::Rpc(-32008, "Attachment upload incomplete");
    finish.validate()?;
    let upload = if ctx.device.is_empty() {
        None
    } else {
        read(ctx, finish.upload)?
    };
    let Some(upload) = upload else {
        return sent(ctx, finish.upload, None)?
            .map(Next::Done)
            .ok_or(INCOMPLETE);
    };
    if upload.paused || upload.next().is_some() || upload.multipart.is_empty() {
        return Err(INCOMPLETE);
    }
    if upload.voice.is_some() && finish.caption.is_some() {
        return Err(Error::Invalid);
    }
    can_send(ctx, upload.conversation)?;
    Ok(Next::Finish(upload, finish))
}

pub(super) fn prepare(ctx: &Context<'_>, command: Command) -> Result<Next, Error> {
    use Command::*;
    if let Finish(finish) = command {
        return prepare_finish(ctx, finish);
    }
    if ctx.device.is_empty() {
        return Err(Error::Rpc(-32008, "Device authentication required"));
    }
    let client_id = command.upload();
    if client_id <= 0 {
        return Err(Error::Invalid);
    }
    if let Begin(ref input) = command {
        input.validate()?;
        if let Some(message) = sent(ctx, client_id, Some(input.conversation))? {
            return Ok(Next::Done(json!({"message":message})));
        }
        begin(ctx, input)?;
    }
    if let Confirm {
        number, ref etag, ..
    } = command
        && (number == 0 || etag.is_empty() || etag.len() > 128)
    {
        return Err(Error::Invalid);
    }
    let Some(mut upload) = read(ctx, client_id)? else {
        if matches!(command, Query { .. } | Resume { .. })
            && let Some(message) = sent(ctx, client_id, None)?
        {
            return Ok(Next::Done(json!({"message":message})));
        }
        return Err(UNAVAILABLE);
    };
    match command {
        Cancel { .. } | Pause { .. } => {
            let cancel = matches!(command, Cancel { .. });
            let state = if cancel { "discarding" } else { "paused" };
            ctx.db.execute(
                "UPDATE attachment_uploads SET state=?,touched=? WHERE id=?",
                params![state, now(), upload.id],
            )?;
            return Ok(if cancel {
                Next::Cancel(upload)
            } else {
                Next::Done(json!({"paused":true}))
            });
        }
        Begin(ref input)
            if upload.size != input.size
                || upload.conversation != input.conversation
                || upload.checksum != input.checksum
                || upload.filename != input.filename
                || upload.media_type != input.media_type
                || upload.voice != input.voice =>
        {
            return Err(UNAVAILABLE);
        }
        _ => {}
    }
    can_send(ctx, upload.conversation)?;
    if matches!(command, Query { .. }) {
        return Ok(Next::Done(
            json!({"state":if upload.paused{"paused"}else{"active"},
            "confirmed":upload.next().map_or(upload.size,|part|part.offset),"size":upload.size}),
        ));
    }
    let confirm = if let Confirm { number, etag, .. } = command {
        if upload.paused {
            return Err(Error::Rpc(-32008, "Upload paused"));
        }
        let part = upload
            .parts
            .get(usize::from(number) - 1)
            .ok_or(Error::Invalid)?;
        if upload.next().is_some_and(|p| number > p.number)
            || (!part.etag.is_empty() && part.etag != etag)
        {
            return Err(Error::Invalid);
        }
        Some((number, etag))
    } else {
        None
    };
    ctx.db.execute(
        "UPDATE attachment_uploads SET state='active',touched=? WHERE id=?",
        [now(), upload.id],
    )?;
    upload.paused = false;
    Ok(Next::Grant(upload, confirm))
}
