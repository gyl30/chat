WITH RECURSIVE
scope(floor) AS (
    SELECT visible_after FROM conversation_members JOIN conversations c ON c.id=conversation_id
    WHERE conversation_id=?2 AND user_id=?1 AND c.kind='group'
),
parents(id,parent) AS (
    SELECT id,reply_to_id FROM messages
    WHERE id=?3 AND conversation_id=?2 AND id>(SELECT floor FROM scope) AND NOT deleted
    UNION ALL
    SELECT m.id,m.reply_to_id FROM parents p JOIN messages m ON m.id=p.parent
    WHERE m.conversation_id=?2 AND m.id<p.id AND m.id>(SELECT floor FROM scope) AND NOT m.deleted
),
thread(id) AS (
    SELECT min(id) FROM parents
    UNION ALL
    SELECT m.id FROM thread t JOIN messages m ON m.reply_to_id=t.id
    WHERE m.conversation_id=?2 AND m.id>t.id AND NOT m.deleted AND (?4 IS NULL OR m.id<?4)
)
SELECT id FROM thread WHERE id IS NOT NULL AND (?4 IS NULL OR id<?4)
ORDER BY id DESC LIMIT ?5
