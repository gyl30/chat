SELECT c.id,c.title,c.owner_id,
       (SELECT count(*) FROM conversation_members m WHERE m.conversation_id=c.id AND m.user_id<>c.owner_id),
       EXISTS(SELECT 1 FROM conversation_members m WHERE m.conversation_id=c.id AND m.user_id=?1),
       u.username
FROM conversations c JOIN users u ON u.id=c.owner_id
WHERE c.kind='channel' AND c.owner_id IS NOT NULL
  AND (?3=0 OR c.id<?3) AND (?2='' OR instr(chat_lower(c.title),chat_lower(?2))>0)
ORDER BY c.id DESC LIMIT 21
