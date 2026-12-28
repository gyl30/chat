INSERT INTO conversations(id,kind,direct_user_low,direct_user_high,title,owner_id,activity,pinned_message_id,
                          announcement,description,avatar_revision,invite_token,join_approval)
SELECT id,kind,direct_user_low,direct_user_high,title,owner_id,activity,pinned_message_id,
       announcement,description,avatar_revision,invite_token,join_approval
FROM conversations_v3;
UPDATE sqlite_sequence
SET seq=max(seq,coalesce((SELECT seq FROM sqlite_sequence WHERE name='conversations_v3'),0))
WHERE name='conversations';
DROP TABLE conversations_v3;
