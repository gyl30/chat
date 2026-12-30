WITH search AS (
    SELECT CASE
        WHEN lower(trim(?2)) GLOB '@channel_[0-9]*' AND substr(trim(?2),10) NOT GLOB '*[^0-9]*' THEN substr(trim(?2),10)
        WHEN trim(?2) GLOB '#[0-9]*' AND substr(trim(?2),2) NOT GLOB '*[^0-9]*' THEN substr(trim(?2),2)
    END AS handle
)
SELECT c.id,c.title,c.owner_id,
       (SELECT count(*) FROM conversation_members m WHERE m.conversation_id=c.id AND m.user_id<>c.owner_id),
       EXISTS(SELECT 1 FROM conversation_members m WHERE m.conversation_id=c.id AND m.user_id=?1),
       u.username
FROM conversations c JOIN users u ON u.id=c.owner_id
CROSS JOIN search
WHERE c.kind='channel' AND c.owner_id IS NOT NULL
  AND (?3=0 OR c.id<?3) AND CASE WHEN handle IS NOT NULL THEN CAST(c.id AS TEXT)=handle
      ELSE ?2='' OR instr(chat_lower(c.title),chat_lower(?2))>0 END
ORDER BY c.id DESC LIMIT 21
