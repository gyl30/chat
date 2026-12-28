use super::{UploadLease, objects, store::RETENTION};
use crate::{Error, now, storage::Database};
use rusqlite::params;
use std::time::Duration;

pub(super) async fn discard(
    db: &Database,
    id: i64,
    key: &str,
    multipart: &str,
) -> Result<(), Error> {
    objects()?.abort(key, multipart).await?;
    db.run(move |s| {
        s.db.execute(
            "DELETE FROM attachment_uploads WHERE id=? AND state='discarding'",
            [id],
        )?;
        Ok(())
    })
    .await
}

pub(super) async fn cleanup(db: &Database) -> Result<(), Error> {
    let mut cursor = 0;
    let cutoff = now() - 60_000;
    loop {
        let stale = db
            .run(move |s| {
                let batch =
                    s.db.prepare_cached(
                        "UPDATE attachment_uploads SET state='discarding' WHERE id IN (
                SELECT id FROM attachment_uploads WHERE id>?1 AND ((state='discarding' AND touched<=?3) OR touched<=?2)
                ORDER BY id LIMIT 64) RETURNING id,object_key,multipart",
                    )?
                    .query_map([cursor, now() - RETENTION, cutoff], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(batch)
            })
            .await?;
        if stale.is_empty() {
            break;
        }
        for (id, key, multipart) in stale {
            cursor = cursor.max(id);
            let Ok(_lease) = UploadLease::acquire(id) else {
                continue;
            };
            if discard(db, id, &key, &multipart).await.is_err() {
                eprintln!("S3 multipart cleanup pending for upload {id}");
            }
        }
    }
    db.run(|s| {
        Ok(s.db.execute(
            "DELETE FROM conversations WHERE id IN (SELECT conversation_id FROM dissolved_groups)
        AND NOT EXISTS(SELECT 1 FROM attachment_uploads WHERE conversation=conversations.id)",
            [],
        )?)
    })
    .await?;
    let mut after = String::new();
    loop {
        let keys = db
            .run(move |s| {
                let batch =
                    s.db.prepare_cached(
                        "UPDATE attachment_cleanup SET reserved_at=0 WHERE object_key IN (
                SELECT object_key FROM attachment_cleanup WHERE reserved_at<=?1 AND object_key>?2
                AND NOT EXISTS(SELECT 1 FROM attachment_uploads u WHERE u.object_key=attachment_cleanup.object_key)
                AND NOT EXISTS(SELECT 1 FROM bundle_items b WHERE b.object_key=attachment_cleanup.object_key)
                AND NOT EXISTS(SELECT 1 FROM message_attachments m WHERE m.object_key=attachment_cleanup.object_key)
                ORDER BY object_key LIMIT 64) RETURNING object_key",
                    )?
                    .query_map(params![cutoff, after], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(batch)
            })
            .await?;
        let Some(last) = keys.iter().max() else {
            break;
        };
        after = last.clone();
        for key in keys {
            if objects()?.remove(&key).await.is_err() {
                eprintln!("S3 object cleanup pending");
                continue;
            }
            db.run(move |s| {
                let tx = s.db.transaction()?;
                tx.execute("DELETE FROM files WHERE object_key=?1 AND EXISTS(SELECT 1 FROM attachment_cleanup WHERE object_key=?1 AND reserved_at=0)", [&key])?;
                tx.execute("DELETE FROM attachment_cleanup WHERE object_key=? AND reserved_at=0", [key])?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        }
    }
    Ok(())
}

pub(super) async fn run(db: Database) {
    loop {
        tokio::time::sleep(Duration::from_secs(300)).await;
        super::recover(&db).await;
    }
}
