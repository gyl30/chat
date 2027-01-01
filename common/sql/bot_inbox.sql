WITH candidates AS (
    SELECT m.id,m.created_at,m.reply_to_id,m.conversation_id,m.sender_id,x.alias,
           CASE WHEN f.object_key IS NULL THEN m.body ELSE coalesce(m.caption,'') END AS text,
           f.filename,f.media_type,f.size,f.checksum,f.object_key
    FROM bots b
    JOIN conversation_members own ON own.user_id=b.user_id
    JOIN readable_messages m ON m.conversation_id=own.conversation_id AND m.id>own.visible_after
    LEFT JOIN bot_bindings x ON x.bot_id=b.user_id AND x.conversation_id=m.conversation_id
    LEFT JOIN message_attachments a ON a.message_id=m.id
    LEFT JOIN files f ON f.object_key=a.object_key
    WHERE b.user_id=?1 AND b.can_receive AND m.id>=?2 AND (NOT ?4 OR m.id=?2)
      AND m.content='message' AND NOT m.deleted AND (?3 OR a.message_id IS NULL)
      AND ((m.conversation_id=b.conversation_id AND m.sender_id=b.owner_id)
        OR (?3 AND x.can_receive AND m.id>x.visible_after
          AND NOT EXISTS (SELECT 1 FROM bots WHERE user_id=m.sender_id)
          AND (EXISTS (SELECT 1 FROM messages r WHERE r.id=m.reply_to_id AND r.conversation_id=m.conversation_id
                       AND r.sender_id=b.user_id AND r.id>max(own.visible_after,x.visible_after) AND NOT r.deleted)
            OR (substr(text,1,1)='@' AND x.alias=substr(text,2,length(x.alias))
                AND substr(text,2+length(x.alias),1) IN ('',' ',char(9),char(10),char(13))))))
    ORDER BY m.id LIMIT 50
)
SELECT json_object('update_id',id,'message',json(
         CASE WHEN ?3 THEN json_object('id',id,'timestamp',created_at,'reply_to',reply_to_id,'text',text,
              'conversation',conversation_id,'sender',sender_id,'alias',alias,'attachment',
              CASE WHEN object_key IS NOT NULL THEN json_object(
                  'filename',filename,'media_type',media_type,'size',size,'checksum',checksum) END)
         ELSE json_object('id',id,'timestamp',created_at,'reply_to',reply_to_id,'text',text) END)),
       object_key,size,checksum
FROM candidates ORDER BY id
