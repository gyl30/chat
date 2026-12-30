UPDATE conversations SET revision=ranked.position
FROM (SELECT id,row_number() OVER (ORDER BY activity,id) AS position FROM conversations) ranked WHERE ranked.id=conversations.id;
UPDATE sync_state SET revision=(SELECT count(*) FROM conversations);
INSERT INTO conversation_exits(user_id,conversation_id,revision)
    SELECT DISTINCT sender_id,conversation_id,0 FROM messages m
    WHERE NOT EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=m.conversation_id AND user_id=m.sender_id);
INSERT INTO message_index(rowid,tokens)
    SELECT id,concat_ws(' ','c'||conversation_id,chat_search_tokens(body),chat_search_tokens(caption)) FROM readable_messages WHERE NOT deleted;
