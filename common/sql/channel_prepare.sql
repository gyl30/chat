DROP VIEW IF EXISTS listed_conversation_members;
DROP INDEX IF EXISTS conversations_direct_pair_idx;
DROP INDEX IF EXISTS channels_directory_idx;
ALTER TABLE conversations RENAME TO conversations_v3;
