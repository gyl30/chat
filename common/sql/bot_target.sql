SELECT actor.id,actor.username
FROM channel_publish_keys k
JOIN bots b ON b.user_id=k.owner AND b.conversation_id=k.conversation
JOIN users u ON u.id=b.user_id AND u.deleted_at IS NULL
JOIN users o ON o.id=b.owner_id AND o.deleted_at IS NULL
JOIN conversations c ON c.id=?2
JOIN users actor ON actor.id=CASE WHEN c.kind='channel' THEN b.owner_id ELSE b.user_id END
LEFT JOIN bot_bindings x ON x.bot_id=b.user_id AND x.conversation_id=c.id
WHERE k.id=?1 AND (NOT ?3 OR b.can_upload)
  AND (c.id=b.conversation_id OR (
    x.can_send AND (NOT ?3 OR x.can_upload) AND (?4=0 OR ?4>x.visible_after) AND (
      (c.kind='group' AND EXISTS (
        SELECT 1 FROM conversation_members own JOIN conversation_members bot USING(conversation_id)
        WHERE own.conversation_id=c.id AND own.user_id=b.owner_id AND bot.user_id=b.user_id
          AND (c.owner_id=b.owner_id OR own.is_admin)
      )) OR (c.kind='channel' AND c.owner_id=b.owner_id AND NOT ?5 AND (?4=0 OR EXISTS (
        SELECT 1 FROM channel_publications p WHERE p.key_id=k.id AND p.message_id=?4
      )))
    )
  ))
