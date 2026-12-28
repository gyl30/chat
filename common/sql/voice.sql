CREATE TABLE files_rebuilt (
    object_key TEXT PRIMARY KEY NOT NULL,
    uploader_id INTEGER NOT NULL REFERENCES users(id),
    upload_client_id INTEGER NOT NULL,
    filename TEXT NOT NULL CHECK (length(CAST(filename AS BLOB)) BETWEEN 1 AND 255),
    media_type TEXT NOT NULL CHECK (media_type IN ('application/octet-stream', 'image/png', 'image/jpeg', 'audio/mp4')),
    size INTEGER NOT NULL CHECK (size >= 0),
    checksum TEXT NOT NULL CHECK (length(checksum) = 64),
    created_at INTEGER NOT NULL,
    duration_ms INTEGER CHECK (duration_ms BETWEEN 1 AND 600000),
    waveform BLOB CHECK (length(waveform) BETWEEN 1 AND 64),
    CHECK ((media_type = 'audio/mp4') = (duration_ms IS NOT NULL)),
    CHECK ((duration_ms IS NULL) = (waveform IS NULL)),
    UNIQUE(uploader_id, upload_client_id)
);
INSERT INTO files_rebuilt(object_key,uploader_id,upload_client_id,filename,media_type,size,checksum,created_at)
    SELECT object_key,uploader_id,upload_client_id,filename,media_type,size,checksum,created_at FROM files;
DROP TABLE files;
ALTER TABLE files_rebuilt RENAME TO files;
ALTER TABLE attachment_uploads ADD COLUMN duration_ms INTEGER;
ALTER TABLE attachment_uploads ADD COLUMN waveform BLOB;
