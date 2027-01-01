SELECT CASE
    WHEN ?3 IS NOT NULL THEN ?2 || ' AND "c' || ?3 || '"'
    WHEN EXISTS (SELECT 1 FROM message_index WHERE message_index MATCH ?2 LIMIT 1 OFFSET 128)
    THEN ?2 || coalesce((
        SELECT ' AND (' || group_concat('"c' || conversation_id || '"', ' OR ') || ')'
        FROM (SELECT conversation_id FROM conversation_members WHERE user_id=?1 LIMIT 201)
        HAVING count(*) < (SELECT count(*) FROM (SELECT 1 FROM conversations LIMIT 201))
    ), '')
    ELSE ?2
END
