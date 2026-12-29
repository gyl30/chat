mod recovery;
mod s3;
mod store;

use crate::{Error, RpcResult, View, now, storage::Database};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::{collections::BTreeSet, sync::Mutex};
use store::Upload;

const UNAVAILABLE: Error = Error::Rpc(-32008, "Upload unavailable");
static OBJECTS: OnceLock<s3::Store> = OnceLock::new();
static ACTIVE: Mutex<BTreeSet<i64>> = Mutex::new(BTreeSet::new());

struct UploadLease(i64);

impl UploadLease {
    fn acquire(id: i64) -> Result<Self, Error> {
        let mut active = ACTIVE.lock().map_err(|_| Error::Server)?;
        if !active.insert(id) {
            return Err(Error::Rpc(-32000, "Upload already in progress"));
        }
        Ok(Self(id))
    }
}

impl Drop for UploadLease {
    fn drop(&mut self) {
        if let Ok(mut active) = ACTIVE.lock() {
            active.remove(&self.0);
        }
    }
}

pub async fn recover(db: &Database) {
    if OBJECTS.get().is_some() && recovery::cleanup(db).await.is_err() {
        eprintln!("Attachment cleanup pending");
    }
}

fn objects() -> Result<&'static s3::Store, Error> {
    OBJECTS.get().ok_or(Error::Server)
}

pub async fn initialize(db: &Database) -> Result<(), Box<dyn std::error::Error>> {
    let (required, reference) = db
        .run(|s| {
            Ok(s.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM files)
        OR EXISTS(SELECT 1 FROM attachment_uploads) OR EXISTS(SELECT 1 FROM attachment_cleanup),
        (SELECT f.object_key FROM files f WHERE NOT EXISTS(SELECT 1 FROM attachment_cleanup c
            WHERE c.object_key=f.object_key AND c.reserved_at=0) LIMIT 1)",
                [],
                |r| Ok((r.get::<_, bool>(0)?, r.get::<_, Option<String>>(1)?)),
            )?)
        })
        .await
        .map_err(|_| "Cannot inspect attachment storage")?;
    let Some(store) = s3::Store::configure()? else {
        if required {
            return Err("Existing attachments require S3 settings".into());
        }
        return Ok(());
    };
    if store.ensure(!required, reference.as_deref()).await.is_err() {
        if required {
            return Err("S3 unavailable for existing attachments".into());
        }
        eprintln!("S3 unavailable, starting text service");
    }
    OBJECTS.set(store).map_err(|_| "S3 already configured")?;
    db.run(|s| {
        Ok(s.db.execute(
            "UPDATE attachment_uploads SET state='paused' WHERE state='active'",
            [],
        )?)
    })
    .await
    .map_err(|_| "Cannot pause interrupted uploads")?;
    recover(db).await;
    tokio::spawn(recovery::run(db.clone()));
    Ok(())
}

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Voice {
    duration_ms: i64,
    waveform: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    conversation: i64,
    client_id: i64,
    size: i64,
    filename: String,
    checksum: String,
    media_type: String,
    voice: Option<Voice>,
}

impl Start {
    fn validate(&self) -> Result<(), Error> {
        let hex = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        };
        let bad_name = |c: char| {
            matches!(c, '/' | '\\' | '\0'..='\u{1f}' | '\u{7f}') || chat_protocol::directional(c)
        };
        let media = match (&self.voice, self.media_type.as_str()) {
            (None, "image/png" | "image/jpeg" | "application/octet-stream") => true,
            (Some(v), "audio/mp4") => {
                self.size <= 8 * 1024 * 1024
                    && (1..=600_000).contains(&v.duration_ms)
                    && (2..=128).contains(&v.waveform.len())
                    && v.waveform.len().is_multiple_of(2)
                    && hex(&v.waveform)
            }
            _ => false,
        };
        if !media
            || self.conversation <= 0
            || !(0..=4 * 1024 * 1024 * 1024).contains(&self.size)
            || !(1..=255).contains(&self.filename.len())
            || self.filename.contains(bad_name)
            || self.checksum.len() != 64
            || !hex(&self.checksum)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publish {
    upload: i64,
    reply_to: Option<i64>,
    caption: Option<String>,
}

impl Publish {
    fn validate(&self) -> Result<(), Error> {
        if self.upload <= 0
            || self.reply_to.is_some_and(|v| v <= 0)
            || self.caption.as_deref().is_some_and(|s| {
                s.contains('\0') || s.trim().is_empty() || s.chars().count() > 1024
            })
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Command {
    Begin(Start),
    Confirm {
        upload: i64,
        number: u16,
        etag: String,
    },
    Resume {
        upload: i64,
    },
    Query {
        upload: i64,
    },
    Pause {
        upload: i64,
    },
    Cancel {
        upload: i64,
    },
    Finish(Publish),
}

impl Command {
    fn upload(&self) -> i64 {
        match self {
            Self::Begin(b) => b.client_id,
            Self::Finish(f) => f.upload,
            Self::Confirm { upload, .. }
            | Self::Resume { upload }
            | Self::Query { upload }
            | Self::Pause { upload }
            | Self::Cancel { upload } => *upload,
        }
    }
}

enum Next {
    Done(Value),
    Cancel(Upload),
    Finish(Upload, Publish),
    Grant(Upload, Option<(u16, String)>),
}

pub fn download(ctx: &View<'_>, _: &str, p: &Value) -> RpcResult {
    if !p.is_object() {
        return Err(Error::Invalid);
    }
    store::download(ctx, store::Download::deserialize(p)?)
}

pub async fn handle(db: &Database, id: u64, method: String, p: Value) -> RpcResult {
    if !p.is_object() || (!p["voice"].is_null() && !p["voice"].is_object()) {
        return Err(Error::Invalid);
    }
    let method = method.strip_suffix("_attachment").ok_or(Error::NotFound)?;
    let command: Command = serde_json::from_value(json!({(method):p}))?;
    let (work, _lease) = db
        .run(move |s| {
            s.transaction(id, |ctx| {
                let work = store::prepare(ctx, command)?;
                let lease = match &work {
                    Next::Cancel(t) | Next::Finish(t, _) => Some(UploadLease::acquire(t.id)?),
                    Next::Grant(t, _) if t.multipart.is_empty() => {
                        Some(UploadLease::acquire(t.id)?)
                    }
                    Next::Grant(_, _) | Next::Done(_) => None,
                };
                Ok((work, lease))
            })
        })
        .await?;
    match work {
        Next::Done(result) => Ok(result),
        Next::Cancel(t) => {
            recovery::discard(db, t.id, &t.key, &t.multipart)
                .await
                .map_err(|_| Error::Rpc(-32000, "Abort pending"))?;
            Ok(json!({"cancelled":true}))
        }
        Next::Finish(t, f) => {
            objects()?
                .complete(&t)
                .await
                .map_err(|_| Error::Rpc(-32000, "Multipart completion failed"))?;
            db.run(move |s| s.transaction(id, |ctx| t.finish(ctx, f)))
                .await
        }
        Next::Grant(t, confirm) => grant(db, id, t, confirm).await,
    }
}

async fn grant(db: &Database, id: u64, mut t: Upload, confirm: Option<(u16, String)>) -> RpcResult {
    let s3 = objects()?;
    if t.multipart.is_empty() {
        let multipart = s3
            .initiate(&t)
            .await
            .map_err(|_| Error::Rpc(-32000, "Could not initiate multipart upload"))?;
        let upload = t.id;
        t.multipart = multipart.clone();
        db.run(move |s| {
            s.transaction(id, |ctx| {
                if ctx.db.execute("UPDATE attachment_uploads SET multipart=? WHERE id=? AND multipart='' AND state='active'", params![multipart, upload])? == 0 {
                    return Err(UNAVAILABLE);
                }
                Ok(())
            })
        })
        .await?;
    }
    let mut verified = None;
    if let Some(part) = t.next()
        && confirm.as_ref().is_none_or(|(n, _)| *n == part.number)
    {
        let saved = s3
            .uploaded(&t, part)
            .await
            .map_err(|_| Error::Rpc(-32000, "Could not list multipart parts"))?;
        if let Some((_, expected)) = confirm
            && saved.as_ref() != Some(&expected)
        {
            return Err(Error::Rpc(-32008, "Part size or ETag mismatch"));
        }
        if let Some(etag) = saved {
            let number = part.number;
            t.parts[usize::from(number) - 1].etag = etag.clone();
            verified = Some((number, etag));
        }
    }
    db.run(move |s| {
        s.transaction(id, |ctx| {
            t.active(ctx)?;
            if let Some((number, etag)) = verified
                && ctx.db.execute(
                    "UPDATE attachment_parts SET etag=?1,confirmed_at=coalesce(confirmed_at,?2)
             WHERE upload=?3 AND number=?4 AND (etag IS NULL OR etag=?1)",
                    params![etag, now(), t.id, number],
                )? == 0
            {
                return Err(UNAVAILABLE);
            }
            let (number, offset, length, url) = match t.next() {
                Some(p) => (p.number, p.offset, p.length, s3.grant(&t, p.number)),
                None => (0, t.size, 0, String::new()),
            };
            Ok(json!({"upload":t.client_id,"size":t.size,"part_size":t.part_size,"part_count":t.parts.len(),
            "number":number,"offset":offset,"length":length,"url":url}))
        })
    })
    .await
}
