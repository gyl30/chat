-- The actor must own the bot and manage this specific destination. Check the
-- alias before the upsert, including edits to a previously bound bot.
INSERT INTO bot_bindings(bot_id,conversation_id,alias,can_receive,can_send,can_upload,visible_after)
SELECT bot_id,conversation,?4,NOT channel AND ?5,?6,?7,
       coalesce((SELECT max(id) FROM messages WHERE conversation_id=?3),0)
FROM bot_targets WHERE owner_id=?1 AND bot_id=?2 AND conversation=?3
  AND NOT EXISTS (SELECT 1 FROM bot_bindings WHERE conversation_id=?3 AND alias=?4 AND bot_id<>?2)
ON CONFLICT(bot_id,conversation_id) DO UPDATE SET
    alias=excluded.alias,can_send=excluded.can_send,can_upload=excluded.can_upload,
    can_receive=excluded.can_receive,
    visible_after=CASE WHEN (NOT can_receive OR alias<>excluded.alias) AND excluded.can_receive THEN excluded.visible_after ELSE visible_after END
