use super::{Command, Next, Publish, Start, Upload, UploadLease, objects, recovery, store};
use crate::{
    Database, Error,
    publishing::{Publication, body::Attachment},
};
use tokio::io::AsyncReadExt;

pub(crate) async fn upload(
    db: &Database,
    publication: Publication,
    input: Attachment,
) -> Result<i64, Error> {
    let Attachment {
        filename,
        size,
        checksum,
        media_type,
        mut file,
        caption,
        reply_to,
    } = input;
    let client_id = publication.client_id;
    let who = publication.who.clone();
    let finish = Publish {
        upload: client_id,
        reply_to,
        caption,
    };
    finish.validate()?;
    let (mut upload, _lease) = db
        .run(move |s| {
            s.publish_as(&who, |ctx| {
                let start = Start {
                    conversation: who.conversation,
                    client_id,
                    size,
                    filename,
                    checksum,
                    media_type: media_type.into(),
                    voice: None,
                };
                let Next::Grant(upload, _) = store::prepare(ctx, Command::Begin(start))? else {
                    return Err(Error::Server);
                };
                let lease = UploadLease::acquire(upload.id)?;
                Ok((upload, lease))
            })
        })
        .await?;
    let id = upload.id;
    let key = upload.key.clone();
    let result = async {
        transfer(db, &mut upload, &mut file, &publication).await?;
        db.run(move |s| {
            s.publish_as(&publication.who, |ctx| {
                let mut sent = false;
                let message = publication.commit(ctx, |ctx| {
                    sent = true;
                    upload.finish(ctx, finish)
                })?;
                Ok((message, sent))
            })
        })
        .await
    }
    .await;
    if !matches!(result, Ok((_, true))) {
        let pending = db
            .run(move |state| {
                Ok(state.db.query_row(
                "UPDATE attachment_uploads SET state='discarding' WHERE id=? RETURNING multipart",
                [id], |r| r.get::<_, String>(0),
            )?)
            })
            .await;
        if let Ok(multipart) = pending {
            let _ = recovery::discard(db, id, &key, &multipart).await;
        }
    }
    result.map(|(id, _)| id)
}

async fn transfer(
    db: &Database,
    t: &mut Upload,
    file: &mut tokio::fs::File,
    publication: &Publication,
) -> Result<(), Error> {
    let s3 = objects()?;
    t.multipart = s3.initiate(t).await?;
    let multipart = t.multipart.clone();
    let id = t.id;
    db.run(move |s| {
        if s.db.execute(
            "UPDATE attachment_uploads SET multipart=? WHERE id=? AND state='active'",
            rusqlite::params![multipart, id],
        )? != 1
        {
            return Err(Error::Server);
        }
        Ok(())
    })
    .await?;
    for index in 0..t.parts.len() {
        let who = publication.who.clone();
        db.read(move |db| who.verify(db)).await?;
        let part = &t.parts[index];
        let mut chunk = vec![0; part.length as usize];
        file.read_exact(&mut chunk)
            .await
            .map_err(|_| Error::Server)?;
        let etag = s3.put_part(t, part.number, chunk).await?;
        t.parts[index].etag = etag;
    }
    s3.complete(t).await
}
