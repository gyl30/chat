-- The actor must own the bot and manage this specific destination. Check the
-- alias before the upsert, including edits to a previously bound bot.
INSERT INTO bot_bindings(bot_id,conversation_id,alias,can_receive,can_send,can_upload,visible_after)
SELECT b.user_id,c.id,?4,c.kind='group' AND ?5,?6,?7,
       coalesce((SELECT max(id) FROM messages WHERE conversation_id=c.id),0)
FROM bots b JOIN conversations c ON c.id=?3
JOIN conversation_members m ON m.conversation_id=c.id AND m.user_id=b.owner_id
WHERE b.owner_id=?1 AND b.user_id=?2 AND c.owner_id IS NOT NULL
  AND (c.owner_id=b.owner_id OR (c.kind='group' AND m.is_admin))
  AND NOT EXISTS (SELECT 1 FROM group_bans WHERE conversation_id=c.id AND user_id=b.user_id)
  AND NOT EXISTS (SELECT 1 FROM bot_bindings WHERE conversation_id=c.id AND alias=?4 AND bot_id<>b.user_id)
ON CONFLICT(bot_id,conversation_id) DO UPDATE SET
    alias=excluded.alias,can_send=excluded.can_send,can_upload=excluded.can_upload,
    can_receive=excluded.can_receive,
    visible_after=CASE WHEN NOT can_receive AND excluded.can_receive THEN excluded.visible_after ELSE visible_after END
