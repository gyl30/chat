UPDATE conversations SET revision=ranked.position
FROM (SELECT id,row_number() OVER (ORDER BY activity,id) AS position FROM conversations) ranked WHERE ranked.id=conversations.id;
UPDATE sync_state SET revision=(SELECT count(*) FROM conversations);
INSERT INTO message_index(rowid,tokens)
    SELECT id,concat_ws(' ','c'||conversation_id,chat_search_tokens(body),chat_search_tokens(caption)) FROM readable_messages WHERE NOT deleted;
