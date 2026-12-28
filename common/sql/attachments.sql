CREATE TABLE message_attachments_rebuilt (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    object_key TEXT NOT NULL REFERENCES files(object_key),
    conversation_id INTEGER NOT NULL REFERENCES conversations(id),
    kind TEXT NOT NULL CHECK (kind IN ('image', 'file', 'voice'))
);
INSERT INTO message_attachments_rebuilt(message_id,object_key,conversation_id,kind)
    SELECT a.message_id,a.object_key,m.conversation_id,
           CASE WHEN f.duration_ms IS NOT NULL THEN 'voice' WHEN instr(f.media_type,'image/')=1 THEN 'image' ELSE 'file' END
    FROM message_attachments a JOIN messages m ON m.id=a.message_id JOIN files f ON f.object_key=a.object_key;
DROP TABLE message_attachments;
ALTER TABLE message_attachments_rebuilt RENAME TO message_attachments;
