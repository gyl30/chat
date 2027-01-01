use crate::{Context, Error, RpcResult, View, contacts, conversations, now, session::Memory};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use flate2::{Decompress, FlushDecompress, Status};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::Cursor;

const MAX_SIZE: usize = 1024 * 1024;
const CHUNK_SIZE: usize = 32 * 1024;
const GROUP_UNAVAILABLE: Error = Error::Rpc(-32006, "Group unavailable");

pub struct Upload {
    id: i64,
    group: Option<i64>,
    bot: Option<i64>,
    size: usize,
    data: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    BeginAvatarUpload {
        size: usize,
        conversation: Option<i64>,
        bot_id: Option<i64>,
    },
    UploadAvatarChunk {
        upload: i64,
        offset: usize,
        data: String,
    },
    FinishAvatarUpload {
        upload: i64,
    },
    CancelAvatarUpload {
        upload: i64,
    },
    ClearAvatar {
        conversation: Option<i64>,
        bot_id: Option<i64>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chunk {
    user: Option<i64>,
    conversation: Option<i64>,
    revision: i64,
    offset: usize,
}

pub fn handle(ctx: &mut Context<'_>, memory: &mut Memory, method: &str, p: &Value) -> RpcResult {
    use Command::*;
    if !p.is_object() {
        return Err(Error::Invalid);
    }
    let command: Command = serde_json::from_value(json!({(method):p}))?;
    match command {
        BeginAvatarUpload {
            size,
            conversation,
            bot_id,
        } if (1..=MAX_SIZE).contains(&size) => {
            authorize(ctx, conversation, bot_id)?;
            if memory.avatars.contains_key(&ctx.id) {
                return Err(Error::Rpc(-32011, "Avatar upload in progress"));
            }
            let id = rand::random_range(1..=i64::MAX);
            memory.avatars.insert(
                ctx.id,
                Upload {
                    id,
                    group: conversation,
                    bot: bot_id,
                    size,
                    data: Vec::new(),
                },
            );
            Ok(json!({"upload":id}))
        }
        UploadAvatarChunk {
            upload,
            offset,
            data,
        } if upload > 0 && !data.is_empty() && data.len() <= 4 * CHUNK_SIZE.div_ceil(3) => {
            let pending = memory
                .avatars
                .get_mut(&ctx.id)
                .filter(|item| item.id == upload)
                .ok_or(Error::Rpc(-32011, "Avatar upload unavailable"))?;
            let bytes = BASE64.decode(data).map_err(|_| Error::Invalid)?;
            if bytes.is_empty()
                || bytes.len() > CHUNK_SIZE
                || offset != pending.data.len()
                || bytes.len() > pending.size - offset
            {
                return Err(Error::Invalid);
            }
            pending.data.extend_from_slice(&bytes);
            Ok(json!({"offset":pending.data.len()}))
        }
        FinishAvatarUpload { upload } if upload > 0 => {
            let pending = memory
                .avatars
                .get(&ctx.id)
                .filter(|item| item.id == upload && item.data.len() == item.size)
                .ok_or(Error::Rpc(
                    -32011,
                    "Avatar upload unavailable or incomplete",
                ))?;
            let group = pending.group;
            let bot = pending.bot;
            let data = memory.avatars.remove(&ctx.id).ok_or(Error::Server)?.data;
            authorize(ctx, group, bot)?;
            validate_png(&data)?;
            save(ctx, group, bot, Some(data))
        }
        CancelAvatarUpload { upload } if upload > 0 => {
            let cancelled = memory
                .avatars
                .get(&ctx.id)
                .is_some_and(|item| item.id == upload);
            if cancelled {
                memory.avatars.remove(&ctx.id);
            }
            Ok(json!({"cancelled":cancelled}))
        }
        ClearAvatar {
            conversation,
            bot_id,
        } => {
            authorize(ctx, conversation, bot_id)?;
            if memory
                .avatars
                .get(&ctx.id)
                .is_some_and(|item| item.group == conversation && item.bot == bot_id)
            {
                memory.avatars.remove(&ctx.id);
            }
            save(ctx, conversation, bot_id, None)
        }
        _ => Err(Error::Invalid),
    }
}

fn authorize(ctx: &View<'_>, group: Option<i64>, bot: Option<i64>) -> Result<(), Error> {
    if let Some(bot) = bot {
        if bot <= 0 || group.is_some() {
            return Err(Error::Invalid);
        }
        if !ctx.db.prepare_cached("SELECT 1 FROM bots b JOIN users u ON u.id=b.user_id WHERE b.owner_id=? AND b.user_id=? AND u.deleted_at IS NULL")?.exists([ctx.user,bot])? {
            return Err(Error::Rpc(-32009,"Bot permission denied"));
        }
    }
    if let Some(group) = group {
        if group <= 0 {
            return Err(Error::Invalid);
        }
        conversations::manager(ctx, group).map_err(|err| match err {
            Error::Rpc(..) => GROUP_UNAVAILABLE,
            _ => err,
        })?;
    }
    Ok(())
}

pub fn read(ctx: &View<'_>, _: &str, p: &Value) -> RpcResult {
    if !p.is_object() {
        return Err(Error::Invalid);
    }
    let Chunk {
        user,
        conversation: group,
        revision,
        offset,
    } = Chunk::deserialize(p)?;
    if revision < 0
        || offset > MAX_SIZE
        || user.is_some() == group.is_some()
        || user.or(group).is_none_or(|id| id <= 0)
    {
        return Err(Error::Invalid);
    }
    let mut stmt = ctx.db.prepare_cached(
        "WITH target AS (
            SELECT u.avatar_revision,a.size,a.media_type,a.data
              FROM users u LEFT JOIN user_avatars a ON a.user_id=u.id WHERE u.id=?1
              AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?1 AND owner_id<>?3
                    AND NOT EXISTS(SELECT 1 FROM bot_bindings b JOIN conversation_members m ON m.conversation_id=b.conversation_id
                                   JOIN conversations c ON c.id=b.conversation_id WHERE c.kind='group' AND b.bot_id=?1 AND m.user_id=?3))
            UNION ALL
            SELECT c.avatar_revision,a.size,a.media_type,a.data
              FROM conversations c JOIN conversation_members m ON m.conversation_id=c.id AND m.user_id=?3
              LEFT JOIN group_avatars a ON a.conversation_id=c.id WHERE c.id=?2 AND c.kind='group'
        )
        SELECT avatar_revision,size,media_type,
            CASE WHEN avatar_revision=?4 AND ?5<size THEN substr(data,?5+1,?6) END
          FROM target WHERE avatar_revision<>?4 OR ?5<=coalesce(size,0)",
    )?;
    let offset = offset as i64;
    stmt.query_row(
        params![user, group, ctx.user, revision, offset, CHUNK_SIZE as i64],
        |r| {
            let current: i64 = r.get(0)?;
            let size: Option<i64> = r.get(1)?;
            let present = size.is_some();
            let (size, offset, media) = if let Some(size) = size
                && current == revision
            {
                (size, offset, r.get::<_, String>(2)?)
            } else {
                (0, 0, String::new())
            };
            let data = r.get::<_, Option<Vec<u8>>>(3)?.unwrap_or_default();
            Ok(json!({
                "user":user.unwrap_or_default(),
                "conversation":group.unwrap_or_default(),
                "avatar_revision":current,
                "has_avatar":present,
                "offset":offset,
                "size":size,
                "media_type":media,
                "data":BASE64.encode(data),
                "has_more":offset + (CHUNK_SIZE as i64) < size,
            }))
        },
    )
    .optional()?
    .ok_or(Error::Rpc(-32010, "Avatar unavailable"))
}

fn save(
    ctx: &mut Context<'_>,
    group: Option<i64>,
    bot: Option<i64>,
    bytes: Option<Vec<u8>>,
) -> RpcResult {
    let id = group.or(bot).unwrap_or(ctx.user);
    let (table, key, parent) = if group.is_some() {
        ("group_avatars", "conversation_id", "conversations")
    } else {
        ("user_avatars", "user_id", "users")
    };
    let changed = if let Some(data) = &bytes {
        ctx.db.execute(
            &format!(
                "INSERT INTO {table}({key},media_type,size,data,updated_at)
            VALUES(?,'image/png',?,?,?) ON CONFLICT({key}) DO UPDATE SET media_type=excluded.media_type,
            size=excluded.size,data=excluded.data,updated_at=excluded.updated_at"
            ),
            params![id, data.len() as i64, data, now()],
        )?
    } else {
        ctx.db
            .execute(&format!("DELETE FROM {table} WHERE {key}=?"), [id])?
    };
    let query = if changed != 0 {
        format!(
            "UPDATE {parent} SET avatar_revision=avatar_revision+1 WHERE id=? RETURNING avatar_revision"
        )
    } else {
        format!("SELECT avatar_revision FROM {parent} WHERE id=?")
    };
    let revision: i64 = ctx.db.query_row(&query, [id], |r| r.get(0))?;
    let state = json!({"avatar_revision":revision,"has_avatar":bytes.is_some()});
    if changed != 0 {
        if let Some(group) = group {
            ctx.changed(group)?;
        } else {
            let mut event = state.clone();
            event["user"] = id.into();
            ctx.notify_all(contacts::audience(ctx.db, id)?, "avatar", event);
        }
    }
    Ok(state)
}

fn compressed_image(data: &[u8]) -> Result<Vec<u8>, Error> {
    let mut chunks = data
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or(Error::Invalid)?;
    let mut compressed = Vec::new();
    while chunks.len() >= 12 {
        let len = u32::from_be_bytes(chunks[..4].try_into().map_err(|_| Error::Invalid)?) as usize;
        if len > chunks.len() - 12 {
            return Err(Error::Invalid);
        }
        match &chunks[4..8] {
            b"acTL" | b"fcTL" | b"fdAT" => return Err(Error::Invalid),
            b"IDAT" => compressed.extend_from_slice(&chunks[8..8 + len]),
            b"IEND" if len == 0 && chunks.len() == 12 => return Ok(compressed),
            b"IEND" => return Err(Error::Invalid),
            _ => {}
        }
        chunks = &chunks[len + 12..];
    }
    Err(Error::Invalid)
}

fn validate_png(bytes: &[u8]) -> Result<(), Error> {
    let compressed = compressed_image(bytes)?;
    let mut options = png::DecodeOptions::default();
    options.set_ignore_checksums(false);
    options.set_skip_ancillary_crc_failures(false);
    options.set_ignore_iccp_chunk(true);
    options.set_ignore_text_chunk(true);
    let mut decoder = png::Decoder::new_with_options(Cursor::new(bytes), options);
    decoder.set_limits(png::Limits {
        bytes: MAX_SIZE * 2,
    });
    let mut reader = decoder.read_info().map_err(|_| Error::Invalid)?;
    if reader.info().size() != (256, 256) {
        return Err(Error::Invalid);
    }
    let mut expected = 0;
    while let Some(row) = reader.next_interlaced_row().map_err(|_| Error::Invalid)? {
        expected += row.data().len() + 1;
    }
    reader.finish().map_err(|_| Error::Invalid)?;
    let mut zlib = Decompress::new(true);
    let status = zlib
        .decompress(
            &compressed,
            &mut vec![0; expected + 1],
            FlushDecompress::Finish,
        )
        .map_err(|_| Error::Invalid)?;
    if status != Status::StreamEnd
        || zlib.total_out() != expected as u64
        || zlib.total_in() != compressed.len() as u64
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grayscale(height: u32) -> Vec<u8> {
        let mut data = Vec::new();
        let mut writer = png::Encoder::new(&mut data, 256, height)
            .write_header()
            .unwrap();
        writer
            .write_image_data(&vec![0; 256 * height as usize])
            .unwrap();
        writer.finish().unwrap();
        data
    }

    #[test]
    fn accepts_only_exactly_one_complete_avatar() {
        let mut image = grayscale(256);
        validate_png(&image).unwrap();
        assert!(matches!(
            validate_png(&image[..image.len() - 1]),
            Err(Error::Invalid)
        ));
        image.push(0);
        assert!(matches!(validate_png(&image), Err(Error::Invalid)));
    }

    #[test]
    fn rejects_scanlines_beyond_the_declared_height() {
        const HEADER_END: usize = 33;
        let normal = grayscale(256);
        let mut extra = grayscale(257);
        extra[..HEADER_END].copy_from_slice(&normal[..HEADER_END]);
        assert!(matches!(validate_png(&extra), Err(Error::Invalid)));
    }
}
