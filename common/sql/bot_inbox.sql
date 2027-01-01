-- Match whole aliases only. Slash command arguments (notably /handoff @role)
-- are local to their recipient. A lone mid-sentence reference is not a task.
WITH whitespace AS NOT MATERIALIZED (
    SELECT id,conversation_id,
           replace(replace(replace(replace(upper(coalesce(caption,body,'')),
                   char(9),' '),char(10),' '),char(13),' '),'　',' ') AS line
    FROM readable_messages WHERE content='message' AND NOT deleted
), normalized AS NOT MATERIALIZED (
    SELECT id,conversation_id,
           trim(replace(replace(replace(replace(replace(line,'，',' '),',',' '),'、',' '),'：',' '),':',' ')) AS words
    FROM whitespace
), targets AS NOT MATERIALIZED (
    SELECT n.id,t.bot_id,t.alias,instr(n.words||' ','@'||upper(t.alias)||' ')=1 AS leading
    FROM normalized n JOIN bot_bindings t ON t.conversation_id=n.conversation_id
    WHERE substr(n.words,1,1)<>'/'
      AND instr(' '||substr(n.words,1,instr(n.words||' /',' /')-1)||' ',' @'||upper(t.alias)||' ')>0
), candidates AS MATERIALIZED (
    SELECT m.id,m.created_at,m.reply_to_id,m.conversation_id,m.sender_id,x.alias,
           max(own.visible_after,x.visible_after) AS floor,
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
            OR (instr(text,'@')>0 AND EXISTS (
                SELECT 1 FROM targets t WHERE t.id=m.id AND t.bot_id=b.user_id
                  AND (t.leading OR EXISTS (SELECT 1 FROM targets other WHERE other.id=m.id AND other.bot_id<>b.user_id)))))))
    ORDER BY m.id LIMIT 50
), requests AS (
    SELECT c.*,CASE
        WHEN c.alias IS NOT NULL AND instr(c.text,'/')>1
          AND instr(upper(substr(c.text,instr(c.text,'/'))),'/AUTO '||upper(c.alias)||' ')=1
          AND EXISTS (SELECT 1 FROM targets t WHERE t.id=c.id AND t.alias=c.alias)
        THEN c.id
        WHEN c.alias IS NOT NULL AND c.reply_to_id>c.floor AND
         (instr(upper(c.text)||' ','@'||upper(c.alias)||' /SUMMARY ')=1
          OR instr(upper(c.text)||' ','@'||upper(c.alias)||' /TAKEOVER ')=1)
        THEN c.reply_to_id END AS source
    FROM candidates c
)
SELECT json_object('update_id',id,'message',json(
         CASE WHEN ?3 THEN json_object('id',id,'timestamp',created_at,'reply_to',reply_to_id,'text',text,
              'conversation',conversation_id,'sender',sender_id,'alias',alias,
              'mentions',json(CASE WHEN alias IS NULL THEN '[]' ELSE
                 (SELECT json_group_array(t.alias ORDER BY t.bot_id) FROM targets t WHERE t.id=q.id) END),
              'context',json(CASE WHEN source IS NOT NULL THEN (
                  SELECT json_object('id',s.id,'text',substr(coalesce(s.caption,s.body,''),1,2048),
                      'truncated',length(coalesce(s.caption,s.body,''))>2048,
                      'answers',json((
                        SELECT json_group_array(json_object('alias',answer.alias,'text',substr(answer.body,1,1024),
                            'truncated',length(answer.body)>1024))
                        FROM (
                          SELECT t.alias,r.body FROM targets t JOIN readable_messages r ON r.id=(
                             SELECT max(m.id) FROM messages m
                             WHERE m.reply_to_id=s.id AND m.conversation_id=q.conversation_id AND NOT m.deleted
                               AND m.id>s.id
                               AND m.sender_id=t.bot_id AND m.content='message'
                               AND (m.id<q.id OR (q.source=q.id AND t.alias<>q.alias AND EXISTS (
                                   SELECT 1 FROM agent_inbox i
                                   WHERE i.bot_id=t.bot_id AND i.conversation=q.conversation_id
                                     AND i.task=q.id AND i.phase='Completed')) ))
                          WHERE t.id=s.id AND r.body IS NOT NULL ORDER BY t.bot_id LIMIT 9
                        ) answer
                      )))
                  FROM readable_messages s WHERE s.id=q.source AND s.conversation_id=q.conversation_id
                    AND s.sender_id=q.sender_id AND NOT s.deleted AND s.content='message'
              ) END),
              'attachment',CASE WHEN object_key IS NOT NULL THEN json_object(
                  'filename',filename,'media_type',media_type,'size',size,'checksum',checksum) END)
         ELSE json_object('id',id,'timestamp',created_at,'reply_to',reply_to_id,'text',text) END)),
       object_key,size,checksum
FROM requests q ORDER BY id
