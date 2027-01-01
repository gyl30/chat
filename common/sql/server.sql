CREATE TABLE IF NOT EXISTS sync_state (
    id INTEGER PRIMARY KEY CHECK(id=1),
    epoch TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO sync_state(id,epoch) VALUES(1,lower(hex(randomblob(8))));

CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE,
    nickname TEXT NOT NULL DEFAULT '' CHECK(length(nickname)<=32),
    signature TEXT NOT NULL DEFAULT '' CHECK(length(signature)<=128),
    password_hash TEXT NOT NULL CHECK (length(password_hash) = 60),
    avatar_revision INTEGER NOT NULL DEFAULT 0 CHECK (avatar_revision >= 0),
    deleted_at INTEGER,
    revision INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS users_revision ON users(revision) WHERE revision>0;

CREATE TABLE IF NOT EXISTS login_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE CHECK(length(token_hash)=64),
    installation TEXT NOT NULL,
    device_name TEXT NOT NULL,
    client_type TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_seen INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX IF NOT EXISTS login_sessions_active_user ON login_sessions(user_id,created_at) WHERE revoked_at IS NULL;

CREATE TABLE IF NOT EXISTS user_avatars (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    media_type TEXT NOT NULL CHECK (media_type IN ('image/png', 'image/jpeg')),
    size INTEGER NOT NULL CHECK (size BETWEEN 1 AND 1048576),
    data BLOB NOT NULL CHECK (length(data) = size),
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS friend_groups (
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 32 AND name <> '我的好友'),
    PRIMARY KEY(owner_id,name)
);

CREATE TABLE IF NOT EXISTS contacts (
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    contact_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    remark TEXT NOT NULL DEFAULT '' CHECK(length(remark)<=32),
    friend_group TEXT,
    FOREIGN KEY(owner_id,friend_group) REFERENCES friend_groups(owner_id,name) ON UPDATE CASCADE,
    PRIMARY KEY (owner_id, contact_id),
    CHECK (owner_id <> contact_id)
);

CREATE TRIGGER IF NOT EXISTS ungroup_friends BEFORE DELETE ON friend_groups BEGIN
    UPDATE contacts SET friend_group=NULL WHERE owner_id=OLD.owner_id AND friend_group=OLD.name;
END;

CREATE TABLE IF NOT EXISTS friend_requests (
    requester_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    recipient_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (requester_id, recipient_id),
    CHECK (requester_id <> recipient_id)
);

CREATE UNIQUE INDEX IF NOT EXISTS friend_requests_pair_unique
    ON friend_requests (min(requester_id, recipient_id), max(requester_id, recipient_id));
CREATE INDEX IF NOT EXISTS friend_requests_recipient_index ON friend_requests (recipient_id, created_at DESC);

CREATE TABLE IF NOT EXISTS user_blocks (
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    blocked_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (owner_id, blocked_id),
    CHECK (owner_id <> blocked_id)
);
CREATE INDEX IF NOT EXISTS user_blocks_blocked_index ON user_blocks (blocked_id);

CREATE TABLE IF NOT EXISTS conversations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('direct', 'group', 'channel')),
    direct_user_low INTEGER REFERENCES users(id) ON DELETE CASCADE,
    direct_user_high INTEGER REFERENCES users(id) ON DELETE CASCADE,
    title TEXT,
    owner_id INTEGER REFERENCES users(id) ON DELETE CASCADE,
    activity INTEGER NOT NULL,
    pinned_message_id INTEGER REFERENCES messages(id) ON DELETE SET NULL,
    announcement TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '' CHECK(length(description)<=256),
    avatar_revision INTEGER NOT NULL DEFAULT 0 CHECK(avatar_revision>=0),
    invite_token TEXT UNIQUE,
    join_approval INTEGER NOT NULL DEFAULT 0 CHECK (join_approval IN (0, 1)),
    revision INTEGER NOT NULL DEFAULT 0,
    CHECK (
        (kind = 'direct' AND direct_user_low IS NOT NULL AND direct_user_high IS NOT NULL
            AND direct_user_low <= direct_user_high AND title IS NULL AND owner_id IS NULL
            AND pinned_message_id IS NULL AND announcement = '' AND invite_token IS NULL AND join_approval = 0)
        OR
        (kind IN ('group', 'channel') AND direct_user_low IS NULL AND direct_user_high IS NULL
            AND title IS NOT NULL AND length(CAST(title AS BLOB)) > 0)
    ),
    CHECK (kind<>'channel' OR (invite_token IS NULL AND join_approval=0)),
    CHECK (invite_token IS NULL OR length(invite_token) = 8),
    CHECK (length(CAST(announcement AS BLOB)) <= 4096),
    FOREIGN KEY (id, owner_id) REFERENCES conversation_members(conversation_id, user_id)
        DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE IF NOT EXISTS group_avatars (
    conversation_id INTEGER PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
    media_type TEXT NOT NULL CHECK (media_type IN ('image/png', 'image/jpeg')),
    size INTEGER NOT NULL CHECK (size BETWEEN 1 AND 1048576),
    data BLOB NOT NULL CHECK (length(data) = size),
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS channels_directory_idx ON conversations(id DESC) WHERE kind='channel' AND owner_id IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS conversations_direct_pair_idx
    ON conversations (direct_user_low, direct_user_high) WHERE kind = 'direct';

CREATE TABLE IF NOT EXISTS conversation_folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 32 AND name <> '未分组'),
    position INTEGER NOT NULL,
    UNIQUE(owner_id,name),
    UNIQUE(owner_id,id)
);

CREATE TABLE IF NOT EXISTS conversation_members (
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    last_read_message_id INTEGER NOT NULL DEFAULT 0 CHECK (last_read_message_id >= 0),
    joined_message_id INTEGER NOT NULL DEFAULT 0 CHECK (joined_message_id >= 0),
    cleared_message_id INTEGER NOT NULL DEFAULT 0 CHECK(cleared_message_id>=0),
    visible_after INTEGER GENERATED ALWAYS AS (max(joined_message_id,cleared_message_id)) VIRTUAL,
    hidden_at INTEGER,
    folder_id INTEGER,
    is_admin INTEGER NOT NULL DEFAULT 0 CHECK (is_admin IN (0, 1)),
    notification_level INTEGER NOT NULL DEFAULT 0 CHECK(notification_level BETWEEN 0 AND 2),
    mute_until INTEGER NOT NULL DEFAULT 0 CHECK(mute_until>=0 AND (notification_level=2 OR mute_until=0)),
    unread_mark_message_id INTEGER CHECK(unread_mark_message_id>=0),
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    revision INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY(user_id,folder_id) REFERENCES conversation_folders(owner_id,id),
    PRIMARY KEY (conversation_id, user_id)
);

CREATE INDEX IF NOT EXISTS conversation_members_user_idx ON conversation_members (user_id, conversation_id);
CREATE TABLE IF NOT EXISTS conversation_exits (
    user_id INTEGER NOT NULL,
    conversation_id INTEGER NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY(user_id,conversation_id)
) WITHOUT ROWID;

CREATE TRIGGER IF NOT EXISTS ungroup_conversations BEFORE DELETE ON conversation_folders BEGIN
    UPDATE conversation_members SET folder_id=NULL WHERE user_id=OLD.owner_id AND folder_id=OLD.id;
END;

CREATE VIEW IF NOT EXISTS listed_conversation_members AS
    SELECT own.* FROM conversation_members own JOIN conversations c ON c.id=own.conversation_id
    WHERE (own.hidden_at IS NULL OR c.activity>own.hidden_at)
      AND (c.kind IN ('group','channel') OR EXISTS(SELECT 1 FROM users peer WHERE peer.id=
          CASE WHEN c.direct_user_low=own.user_id THEN c.direct_user_high ELSE c.direct_user_low END
          AND (peer.deleted_at IS NOT NULL OR EXISTS(SELECT 1 FROM contacts WHERE owner_id=own.user_id AND contact_id=peer.id))));

CREATE TABLE IF NOT EXISTS group_member_mutes (
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    until INTEGER NOT NULL CHECK(until=-1 OR until>0),
    PRIMARY KEY(conversation_id,user_id)
);
CREATE TABLE IF NOT EXISTS group_mutes (
    conversation_id INTEGER PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS dissolved_groups (
    conversation_id INTEGER PRIMARY KEY,
    owner_id INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS archives (
    month TEXT PRIMARY KEY NOT NULL,
    object_key TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
    state TEXT NOT NULL CHECK(state IN ('building','complete','failed')),
    sha256 TEXT,
    first_id INTEGER,
    last_id INTEGER,
    message_count INTEGER,
    updated_at INTEGER NOT NULL,
    error TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    sender_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    body TEXT,
    markdown INTEGER NOT NULL DEFAULT 0 CHECK(markdown IN (0,1)),
    content TEXT NOT NULL DEFAULT 'message' CHECK(content IN ('message','bundle','poll')),
    mention_all INTEGER NOT NULL DEFAULT 0 CHECK(mention_all IN (0,1)),
    archive_key TEXT REFERENCES archives(object_key),
    forward_source INTEGER,
    original_sender INTEGER REFERENCES users(id),

    created_at INTEGER NOT NULL,
    reply_to_id INTEGER REFERENCES messages(id) ON DELETE SET NULL DEFERRABLE INITIALLY DEFERRED,
    edited_at INTEGER,
    deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
    reaction_revision INTEGER NOT NULL DEFAULT 0 CHECK (reaction_revision >= 0),
    client_id INTEGER CHECK (client_id IS NULL OR client_id > 0),
    caption TEXT CHECK (caption IS NULL OR (deleted=0 AND length(caption) > 0)),
    revision INTEGER NOT NULL DEFAULT 0,
    CHECK ((forward_source IS NULL) = (original_sender IS NULL)),
    CHECK ((archive_key IS NOT NULL AND body IS NULL AND deleted=0) OR
           (archive_key IS NULL AND body IS NOT NULL AND ((deleted=1 AND body='') OR (deleted=0 AND length(body)>0))))
);

CREATE VIEW IF NOT EXISTS readable_messages AS
    SELECT id,conversation_id,sender_id,coalesce(body,chat_archive_body(archive_key,id)) AS body,
           created_at,reply_to_id,edited_at,deleted,reaction_revision,client_id,forward_source,original_sender,markdown,mention_all,content,caption,revision FROM messages;

CREATE INDEX IF NOT EXISTS messages_conversation_covering ON messages (conversation_id, id DESC, sender_id, deleted);
CREATE INDEX IF NOT EXISTS messages_replies ON messages(reply_to_id,conversation_id,id) WHERE reply_to_id IS NOT NULL AND NOT deleted;
DROP INDEX IF EXISTS messages_conversation_idx;
CREATE INDEX IF NOT EXISTS messages_revision ON messages(conversation_id,revision) WHERE revision>0;
CREATE INDEX IF NOT EXISTS messages_mention_all ON messages(conversation_id,id) WHERE mention_all AND deleted=0;
CREATE UNIQUE INDEX IF NOT EXISTS messages_sender_client_id ON messages (sender_id, client_id) WHERE client_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS message_bookmarks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    UNIQUE(user_id,message_id)
);
CREATE INDEX IF NOT EXISTS message_bookmarks_page ON message_bookmarks(user_id,id DESC);
CREATE TABLE IF NOT EXISTS conversation_drafts (
    user_id INTEGER NOT NULL,
    conversation_id INTEGER NOT NULL,
    body TEXT NOT NULL,
    reply_to INTEGER NOT NULL DEFAULT 0 CHECK(reply_to>=0),
    markdown INTEGER NOT NULL DEFAULT 0 CHECK(markdown IN (0,1)),
    mention_all INTEGER NOT NULL DEFAULT 0 CHECK(mention_all IN (0,1)),
    edited_at INTEGER NOT NULL CHECK(edited_at>0),
    PRIMARY KEY(user_id,conversation_id),
    FOREIGN KEY(conversation_id,user_id) REFERENCES conversation_members(conversation_id,user_id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS message_bookmarks_message ON message_bookmarks(message_id);

CREATE TABLE IF NOT EXISTS attachment_cleanup (
    object_key TEXT PRIMARY KEY NOT NULL,
    reserved_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS attachment_cleanup_age ON attachment_cleanup (reserved_at, object_key);

CREATE TABLE IF NOT EXISTS message_reactions (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    emoji TEXT NOT NULL CHECK (emoji IN ('👍', '❤️', '😂', '😮', '😢', '🎉')),
    PRIMARY KEY (message_id, user_id)
);

CREATE TABLE IF NOT EXISTS message_mentions (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (message_id, user_id)
);

CREATE INDEX IF NOT EXISTS message_mentions_user_message ON message_mentions(user_id,message_id);

CREATE TABLE IF NOT EXISTS group_join_requests (
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (conversation_id, user_id)
);
CREATE TABLE IF NOT EXISTS files (
    object_key TEXT PRIMARY KEY NOT NULL,
    uploader_id INTEGER NOT NULL REFERENCES users(id),
    upload_client_id INTEGER NOT NULL,
    filename TEXT NOT NULL CHECK (length(CAST(filename AS BLOB)) BETWEEN 1 AND 255),
    media_type TEXT NOT NULL CHECK (media_type IN ('application/octet-stream', 'image/png', 'image/jpeg', 'audio/mp4')),
    size INTEGER NOT NULL CHECK (size >= 0),
    checksum TEXT NOT NULL CHECK (length(checksum) = 64),
    created_at INTEGER NOT NULL,
    duration_ms INTEGER CHECK (duration_ms BETWEEN 1 AND 600000),
    waveform BLOB CHECK (length(waveform) BETWEEN 1 AND 64),
    CHECK ((media_type = 'audio/mp4') = (duration_ms IS NOT NULL)),
    CHECK ((duration_ms IS NULL) = (waveform IS NULL)),
    UNIQUE(uploader_id, upload_client_id)
);
CREATE TABLE IF NOT EXISTS message_attachments (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    object_key TEXT NOT NULL REFERENCES files(object_key),
    conversation_id INTEGER NOT NULL REFERENCES conversations(id),
    kind TEXT NOT NULL CHECK (kind IN ('image', 'file', 'voice'))
);
CREATE INDEX IF NOT EXISTS attachments_file ON message_attachments(object_key);
CREATE INDEX IF NOT EXISTS attachments_conversation ON message_attachments(conversation_id, kind, message_id);
CREATE TABLE IF NOT EXISTS polls (
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL DEFAULT 1,
    anonymous INTEGER NOT NULL,
    multiple INTEGER NOT NULL,
    correct INTEGER NOT NULL DEFAULT 0,
    explanation TEXT NOT NULL DEFAULT '',
    closed INTEGER NOT NULL DEFAULT 0 CHECK(closed IN (0,1))
);
CREATE TABLE IF NOT EXISTS poll_options (
    message INTEGER NOT NULL REFERENCES polls(message) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position BETWEEN 1 AND 10),
    label TEXT NOT NULL CHECK(length(label) BETWEEN 1 AND 80),
    PRIMARY KEY(message,position), UNIQUE(message,label)
);
CREATE TABLE IF NOT EXISTS poll_votes (
    message INTEGER NOT NULL REFERENCES polls(message) ON DELETE CASCADE,
    user INTEGER NOT NULL REFERENCES users(id),
    choices INTEGER NOT NULL CHECK(choices BETWEEN 1 AND 1023),
    voted_revision INTEGER NOT NULL,
    PRIMARY KEY(message,user)
);
CREATE TABLE IF NOT EXISTS bundle_items (
    parent INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position BETWEEN 1 AND 50),
    author TEXT NOT NULL,
    created INTEGER NOT NULL,
    body TEXT NOT NULL,
    markdown INTEGER NOT NULL,
    object_key TEXT REFERENCES files(object_key),
    caption TEXT CHECK (caption IS NULL OR (object_key IS NOT NULL AND length(caption) > 0)),
    PRIMARY KEY(parent,position)
);
CREATE INDEX IF NOT EXISTS bundle_files ON bundle_items(object_key) WHERE object_key IS NOT NULL;
CREATE TRIGGER IF NOT EXISTS release_message_attachments AFTER DELETE ON message_attachments
WHEN NOT EXISTS(SELECT 1 FROM message_attachments WHERE object_key=OLD.object_key)
 AND NOT EXISTS(SELECT 1 FROM bundle_items WHERE object_key=OLD.object_key)
BEGIN
    INSERT INTO attachment_cleanup(object_key,reserved_at) VALUES(OLD.object_key,0);
END;
CREATE TRIGGER IF NOT EXISTS claim_message_attachments AFTER INSERT ON message_attachments
BEGIN
    DELETE FROM attachment_cleanup WHERE object_key=NEW.object_key AND reserved_at>0;
END;
CREATE TRIGGER IF NOT EXISTS release_bundle_file AFTER DELETE ON bundle_items
WHEN OLD.object_key IS NOT NULL AND NOT EXISTS(SELECT 1 FROM bundle_items WHERE object_key=OLD.object_key)
 AND NOT EXISTS(SELECT 1 FROM message_attachments WHERE object_key=OLD.object_key)
BEGIN
    INSERT INTO attachment_cleanup(object_key,reserved_at) VALUES(OLD.object_key,0);
END;
CREATE TRIGGER IF NOT EXISTS discard_deleted_message_attachment AFTER UPDATE OF deleted ON messages
WHEN NEW.deleted=1 AND OLD.deleted=0
BEGIN
    DELETE FROM polls WHERE message=NEW.id;
    DELETE FROM bundle_items WHERE parent=NEW.id;
    DELETE FROM message_attachments WHERE message_id=NEW.id;
END;

CREATE TABLE IF NOT EXISTS attachment_uploads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id),
    device TEXT NOT NULL,
    client_id INTEGER NOT NULL CHECK(client_id > 0),
    conversation INTEGER NOT NULL REFERENCES conversations(id),
    object_key TEXT NOT NULL UNIQUE DEFAULT ('attachments/' || lower(hex(randomblob(24)))),
    multipart TEXT NOT NULL DEFAULT '',
    filename TEXT NOT NULL,
    media_type TEXT NOT NULL,
    size INTEGER NOT NULL CHECK(size >= 0),
    checksum TEXT NOT NULL CHECK(length(checksum)=64),
    part_size INTEGER NOT NULL CHECK(part_size > 0),
    state TEXT NOT NULL CHECK(state IN ('active','paused','discarding')),
    created_at INTEGER NOT NULL,
    touched INTEGER NOT NULL,
    duration_ms INTEGER,
    waveform BLOB,
    UNIQUE(user_id,client_id)
);
CREATE INDEX IF NOT EXISTS attachment_upload_expiry ON attachment_uploads(touched);
CREATE TABLE IF NOT EXISTS attachment_parts (
    upload INTEGER NOT NULL REFERENCES attachment_uploads(id) ON DELETE CASCADE,
    number INTEGER NOT NULL CHECK(number > 0),
    offset INTEGER NOT NULL CHECK(offset >= 0),
    length INTEGER NOT NULL CHECK(length >= 0),
    etag TEXT,
    confirmed_at INTEGER,
    PRIMARY KEY(upload, number)
);

CREATE VIRTUAL TABLE IF NOT EXISTS message_index USING fts5(tokens, content='', contentless_delete=1, detail=none, tokenize='ascii');
CREATE TRIGGER IF NOT EXISTS revise_added_message AFTER INSERT ON messages BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE messages SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.id;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.conversation_id;
    INSERT INTO message_index(rowid,tokens)
        SELECT id,concat_ws(' ','c'||conversation_id,chat_search_tokens(body),chat_search_tokens(caption)) FROM readable_messages WHERE id=NEW.id AND NOT deleted;
END;
CREATE TRIGGER IF NOT EXISTS revise_changed_message AFTER UPDATE OF edited_at,caption,deleted,reaction_revision ON messages BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE messages SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.id;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.conversation_id;
END;
CREATE TRIGGER IF NOT EXISTS index_changed_message AFTER UPDATE OF edited_at,caption,deleted ON messages BEGIN
    DELETE FROM message_index WHERE rowid=NEW.id;
    INSERT INTO message_index(rowid,tokens)
        SELECT id,concat_ws(' ','c'||conversation_id,chat_search_tokens(body),chat_search_tokens(caption)) FROM readable_messages WHERE id=NEW.id AND NOT deleted;
END;
CREATE TRIGGER IF NOT EXISTS unindex_removed_message AFTER DELETE ON messages BEGIN
    DELETE FROM message_index WHERE rowid=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS revise_changed_poll AFTER UPDATE OF revision ON polls BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE messages SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.message;
END;
CREATE TRIGGER IF NOT EXISTS revise_changed_conversation AFTER UPDATE OF title,owner_id,pinned_message_id,announcement,description,avatar_revision,join_approval ON conversations BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS revise_muted_group AFTER INSERT ON group_mutes BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.conversation_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_unmuted_group AFTER DELETE ON group_mutes BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=OLD.conversation_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_added_join_request AFTER INSERT ON group_join_requests BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.conversation_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_removed_join_request AFTER DELETE ON group_join_requests BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=OLD.conversation_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_added_member AFTER INSERT ON conversation_members BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversation_members SET revision=(SELECT revision FROM sync_state) WHERE conversation_id=NEW.conversation_id AND user_id=NEW.user_id;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.conversation_id;
    DELETE FROM conversation_exits WHERE user_id=NEW.user_id AND conversation_id=NEW.conversation_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_changed_member AFTER UPDATE OF last_read_message_id,joined_message_id,cleared_message_id,hidden_at,folder_id,is_admin,
    notification_level,mute_until,unread_mark_message_id,pinned ON conversation_members BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversation_members SET revision=(SELECT revision FROM sync_state) WHERE conversation_id=NEW.conversation_id AND user_id=NEW.user_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_removed_member AFTER DELETE ON conversation_members BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversations SET revision=(SELECT revision FROM sync_state) WHERE id=OLD.conversation_id;
    INSERT INTO conversation_exits(user_id,conversation_id,revision) SELECT OLD.user_id,OLD.conversation_id,revision FROM sync_state;
END;
CREATE TRIGGER IF NOT EXISTS revise_muted_member AFTER INSERT ON group_member_mutes BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversation_members SET revision=(SELECT revision FROM sync_state) WHERE conversation_id=NEW.conversation_id AND user_id=NEW.user_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_remuted_member AFTER UPDATE ON group_member_mutes BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversation_members SET revision=(SELECT revision FROM sync_state) WHERE conversation_id=NEW.conversation_id AND user_id=NEW.user_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_unmuted_member AFTER DELETE ON group_member_mutes BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversation_members SET revision=(SELECT revision FROM sync_state) WHERE conversation_id=OLD.conversation_id AND user_id=OLD.user_id;
END;
CREATE TRIGGER IF NOT EXISTS revise_changed_user AFTER UPDATE OF username,nickname,avatar_revision,deleted_at ON users BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE users SET revision=(SELECT revision FROM sync_state) WHERE id=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS revise_added_contact AFTER INSERT ON contacts BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversation_members SET revision=(SELECT revision FROM sync_state) WHERE user_id=NEW.owner_id AND conversation_id=
        (SELECT id FROM conversations WHERE kind='direct' AND direct_user_low=min(NEW.owner_id,NEW.contact_id)
            AND direct_user_high=max(NEW.owner_id,NEW.contact_id));
END;
CREATE TRIGGER IF NOT EXISTS revise_changed_contact AFTER UPDATE OF remark ON contacts BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversation_members SET revision=(SELECT revision FROM sync_state) WHERE user_id=NEW.owner_id AND conversation_id=
        (SELECT id FROM conversations WHERE kind='direct' AND direct_user_low=min(NEW.owner_id,NEW.contact_id)
            AND direct_user_high=max(NEW.owner_id,NEW.contact_id));
END;
CREATE TRIGGER IF NOT EXISTS revise_removed_contact AFTER DELETE ON contacts BEGIN
    UPDATE sync_state SET revision=revision+1;
    UPDATE conversation_members SET revision=(SELECT revision FROM sync_state) WHERE user_id=OLD.owner_id AND conversation_id=
        (SELECT id FROM conversations WHERE kind='direct' AND direct_user_low=min(OLD.owner_id,OLD.contact_id)
            AND direct_user_high=max(OLD.owner_id,OLD.contact_id));
END;

CREATE TABLE IF NOT EXISTS channel_publish_keys (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    owner INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    digest TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    last_used_at INTEGER
);
CREATE INDEX IF NOT EXISTS channel_publish_keys_channel ON channel_publish_keys(conversation,owner);
CREATE TABLE IF NOT EXISTS channel_publications (
    key_id INTEGER NOT NULL REFERENCES channel_publish_keys(id) ON DELETE CASCADE,
    request_id TEXT,
    fingerprint TEXT NOT NULL,
    message_id INTEGER NOT NULL PRIMARY KEY,
    created_at INTEGER NOT NULL,
    UNIQUE(key_id,request_id)
);
CREATE INDEX IF NOT EXISTS channel_publications_time ON channel_publications(key_id,created_at);
CREATE TRIGGER IF NOT EXISTS invalidate_channel_publish_keys AFTER UPDATE OF owner_id ON conversations
WHEN OLD.owner_id IS NOT NEW.owner_id BEGIN
    DELETE FROM channel_publish_keys WHERE conversation=OLD.id;
END;

-- Each bot has one private direct conversation. Authorization and message
-- deduplication use the existing publishing key tables, scoped to that conversation.
CREATE TABLE IF NOT EXISTS bots (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    conversation_id INTEGER NOT NULL UNIQUE REFERENCES conversations(id) ON DELETE CASCADE,
    can_receive INTEGER NOT NULL CHECK(can_receive IN (0,1)),
    can_upload INTEGER NOT NULL CHECK(can_upload IN (0,1)),
    created_at INTEGER NOT NULL,
    CHECK(user_id <> owner_id)
);
CREATE INDEX IF NOT EXISTS bots_owner ON bots(owner_id,user_id);

CREATE TRIGGER IF NOT EXISTS bot_direct_pair BEFORE INSERT ON bots
WHEN NOT EXISTS (SELECT 1 FROM conversations WHERE id=NEW.conversation_id AND kind='direct'
    AND direct_user_low=min(NEW.owner_id,NEW.user_id) AND direct_user_high=max(NEW.owner_id,NEW.user_id))
BEGIN
    SELECT RAISE(ABORT,'Invalid bot conversation');
END;

CREATE TABLE IF NOT EXISTS bot_bindings (
    bot_id INTEGER NOT NULL REFERENCES bots(user_id) ON DELETE CASCADE,
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    alias TEXT NOT NULL COLLATE NOCASE CHECK(length(alias) BETWEEN 1 AND 32 AND alias NOT GLOB '*[^A-Za-z0-9_]*'),
    can_receive INTEGER NOT NULL CHECK(can_receive IN (0,1)),
    can_send INTEGER NOT NULL CHECK(can_send IN (0,1)),
    can_upload INTEGER NOT NULL CHECK(can_upload IN (0,1)),
    visible_after INTEGER NOT NULL CHECK(visible_after>=0),
    PRIMARY KEY(bot_id,conversation_id),
    UNIQUE(conversation_id,alias)
);

-- Shared by the settings picker and the write-time authorization check.
CREATE VIEW IF NOT EXISTS bot_targets AS
    SELECT b.user_id AS bot_id,b.owner_id,c.id AS conversation,c.title,c.kind='channel' AS channel
    FROM bots b JOIN conversation_members m ON m.user_id=b.owner_id
    JOIN conversations c ON c.id=m.conversation_id
    WHERE c.owner_id IS NOT NULL AND (c.owner_id=b.owner_id OR (c.kind='group' AND m.is_admin))
        AND NOT EXISTS (SELECT 1 FROM group_bans WHERE conversation_id=c.id AND user_id=b.user_id);

CREATE VIEW IF NOT EXISTS bot_capabilities AS
    SELECT x.bot_id,x.conversation_id AS conversation,t.title,t.channel,x.alias,
           b.can_receive AND x.can_receive AND NOT t.channel AS can_receive,
           x.can_send,b.can_upload AND x.can_send AND x.can_upload AS can_upload
    FROM bot_bindings x JOIN bots b ON b.user_id=x.bot_id
    JOIN bot_targets t ON t.bot_id=x.bot_id AND t.conversation=x.conversation_id
    WHERE t.channel OR EXISTS (SELECT 1 FROM conversation_members
        WHERE conversation_id=x.conversation_id AND user_id=x.bot_id);

CREATE TABLE IF NOT EXISTS agent_snapshots (
    key_id INTEGER PRIMARY KEY REFERENCES channel_publish_keys(id) ON DELETE CASCADE,
    seen INTEGER NOT NULL,
    tasks TEXT NOT NULL
);

CREATE TRIGGER IF NOT EXISTS clear_agent_snapshot AFTER UPDATE OF can_receive ON bots
WHEN NOT NEW.can_receive BEGIN
    DELETE FROM agent_snapshots WHERE key_id IN (SELECT id FROM channel_publish_keys WHERE owner=NEW.user_id);
END;

CREATE VIEW IF NOT EXISTS agent_inbox AS
    SELECT b.owner_id,b.user_id AS bot_id,coalesce(m.conversation_id,b.conversation_id) AS conversation,u.nickname AS name,
           s.seen,unixepoch()-s.seen BETWEEN 0 AND 90 AS online,
           coalesce(j.value->>'id',0) AS task,coalesce(j.value->>'session','') AS session,
           coalesce(j.value->>'phase','Idle') AS phase
    FROM agent_snapshots s JOIN channel_publish_keys k ON k.id=s.key_id
    JOIN bots b ON b.user_id=k.owner AND b.conversation_id=k.conversation AND b.can_receive
    JOIN users u ON u.id=b.user_id AND u.deleted_at IS NULL
    LEFT JOIN json_each(s.tasks) j ON EXISTS (
        SELECT 1 FROM messages x
        JOIN conversation_members own ON own.conversation_id=x.conversation_id AND own.user_id=b.owner_id
        JOIN conversation_members member ON member.conversation_id=x.conversation_id AND member.user_id=b.user_id
        LEFT JOIN bot_bindings link ON link.bot_id=b.user_id AND link.conversation_id=x.conversation_id
        WHERE x.id=j.value->>'id' AND NOT x.deleted AND x.id>max(own.visible_after,member.visible_after)
          AND ((x.conversation_id=b.conversation_id AND x.sender_id=b.owner_id)
            OR (link.can_receive AND x.id>link.visible_after)))
    LEFT JOIN messages m ON m.id=j.value->>'id';

-- Replace the original v5 direct-only guard without dropping existing bots.
DROP TRIGGER IF EXISTS bot_private_membership;
CREATE TRIGGER IF NOT EXISTS bot_scoped_membership BEFORE INSERT ON conversation_members
WHEN EXISTS (SELECT 1 FROM bots WHERE user_id=NEW.user_id AND conversation_id<>NEW.conversation_id
    AND NOT EXISTS (SELECT 1 FROM bot_bindings a JOIN conversations c ON c.id=a.conversation_id
                    WHERE a.bot_id=NEW.user_id AND a.conversation_id=NEW.conversation_id AND c.kind='group'))
    OR EXISTS (SELECT 1 FROM bots WHERE conversation_id=NEW.conversation_id AND NEW.user_id NOT IN (user_id,owner_id))
BEGIN
    SELECT RAISE(ABORT,'Private bot conversation');
END;

CREATE TRIGGER IF NOT EXISTS bind_bot_member AFTER INSERT ON bot_bindings
WHEN (SELECT kind FROM conversations WHERE id=NEW.conversation_id)='group' BEGIN
    INSERT INTO conversation_members(conversation_id,user_id,joined_message_id,last_read_message_id)
    VALUES(NEW.conversation_id,NEW.bot_id,NEW.visible_after,NEW.visible_after);
END;

CREATE TRIGGER IF NOT EXISTS unbind_bot_member AFTER DELETE ON bot_bindings BEGIN
    DELETE FROM conversation_members WHERE conversation_id=OLD.conversation_id AND user_id=OLD.bot_id;
END;

CREATE TRIGGER IF NOT EXISTS unbind_removed_bots AFTER DELETE ON conversation_members BEGIN
    DELETE FROM bot_bindings WHERE conversation_id=OLD.conversation_id
        AND (bot_id=OLD.user_id OR bot_id IN (SELECT user_id FROM bots WHERE owner_id=OLD.user_id));
END;

CREATE TRIGGER IF NOT EXISTS unbind_demoted_bots AFTER UPDATE OF is_admin ON conversation_members
WHEN OLD.is_admin AND NOT NEW.is_admin AND NEW.user_id<>(SELECT owner_id FROM conversations WHERE id=NEW.conversation_id) BEGIN
    DELETE FROM bot_bindings WHERE conversation_id=NEW.conversation_id AND bot_id IN (SELECT user_id FROM bots WHERE owner_id=NEW.user_id);
END;

CREATE TRIGGER IF NOT EXISTS unbind_transferred_bots AFTER UPDATE OF owner_id ON conversations
WHEN NEW.owner_id IS NOT OLD.owner_id BEGIN
    DELETE FROM bot_bindings WHERE conversation_id=NEW.id AND
        (NEW.owner_id IS NULL OR NEW.kind='channel' OR bot_id NOT IN (
            SELECT b.user_id FROM bots b JOIN conversation_members m ON m.user_id=b.owner_id
            WHERE m.conversation_id=NEW.id AND (m.is_admin OR m.user_id=NEW.owner_id)));
END;

CREATE TRIGGER IF NOT EXISTS unbind_deleted_bots AFTER UPDATE OF deleted_at ON users
WHEN NEW.deleted_at IS NOT NULL BEGIN
    DELETE FROM bot_bindings WHERE bot_id=NEW.id OR bot_id IN (SELECT user_id FROM bots WHERE owner_id=NEW.id);
    DELETE FROM contacts WHERE (owner_id=NEW.id OR contact_id=NEW.id) AND EXISTS (SELECT 1 FROM bots WHERE user_id=NEW.id);
    DELETE FROM user_avatars WHERE user_id=NEW.id AND EXISTS (SELECT 1 FROM bots WHERE user_id=NEW.id);
END;

CREATE TRIGGER IF NOT EXISTS bot_receive_resumed AFTER UPDATE OF can_receive ON bots
WHEN NOT OLD.can_receive AND NEW.can_receive BEGIN
    UPDATE bot_bindings SET visible_after=coalesce((SELECT max(id) FROM messages WHERE conversation_id=bot_bindings.conversation_id),0)
    WHERE bot_id=NEW.user_id;
END;

CREATE TRIGGER IF NOT EXISTS bot_private_contact BEFORE INSERT ON contacts
WHEN EXISTS (SELECT 1 FROM bots WHERE (user_id=NEW.contact_id AND owner_id<>NEW.owner_id)
    OR (user_id=NEW.owner_id AND owner_id<>NEW.contact_id))
BEGIN
    SELECT RAISE(ABORT,'Private bot contact');
END;

CREATE TRIGGER IF NOT EXISTS bot_no_friend_requests BEFORE INSERT ON friend_requests
WHEN EXISTS (SELECT 1 FROM bots WHERE user_id IN (NEW.requester_id,NEW.recipient_id))
BEGIN
    SELECT RAISE(ABORT,'Bot cannot receive friend requests');
END;

CREATE TRIGGER IF NOT EXISTS bot_no_login BEFORE INSERT ON login_sessions
WHEN EXISTS (SELECT 1 FROM bots WHERE user_id=NEW.user_id)
BEGIN
    SELECT RAISE(ABORT,'Bot cannot log in');
END;

CREATE TRIGGER IF NOT EXISTS revoke_deleted_bot_keys AFTER UPDATE OF deleted_at ON users
WHEN NEW.deleted_at IS NOT NULL BEGIN
    DELETE FROM channel_publish_keys WHERE conversation IN (
        SELECT conversation_id FROM bots WHERE owner_id=NEW.id OR user_id=NEW.id
    );
END;

-- Extra invitations are independent of the group's permanent invite_token.
CREATE TABLE IF NOT EXISTS group_invites (
    token TEXT PRIMARY KEY NOT NULL,
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    expires_at INTEGER NOT NULL,
    max_uses INTEGER NOT NULL,
    uses INTEGER NOT NULL DEFAULT 0 CHECK (uses BETWEEN 0 AND max_uses)
);
CREATE INDEX IF NOT EXISTS group_invites_by_group ON group_invites(conversation_id, expires_at);

CREATE TABLE IF NOT EXISTS group_bans (
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (conversation_id, user_id)
);

CREATE TABLE IF NOT EXISTS group_audit (
    id INTEGER PRIMARY KEY,
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    actor INTEGER NOT NULL REFERENCES users(id),
    action TEXT NOT NULL,
    target INTEGER REFERENCES users(id),
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS group_audit_by_group ON group_audit(conversation_id, id DESC);

-- Pending requests reserve no uses. Remember which extra invitation must
-- still be usable when the moderator approves the request.
CREATE TABLE IF NOT EXISTS group_invite_claims (
    conversation_id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    token TEXT NOT NULL,
    PRIMARY KEY (conversation_id, user_id),
    FOREIGN KEY (conversation_id,user_id) REFERENCES group_join_requests(conversation_id,user_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS group_invite_claim_token ON group_invite_claims(token);
CREATE VIEW IF NOT EXISTS active_group_invites AS
    SELECT * FROM group_invites WHERE uses < max_uses AND expires_at > unixepoch('subsec') * 1000;
CREATE VIEW IF NOT EXISTS available_group_tokens AS
    SELECT conversation_id,token FROM active_group_invites
    UNION ALL SELECT id,invite_token FROM conversations WHERE invite_token IS NOT NULL;
CREATE VIEW IF NOT EXISTS active_group_requests AS
    SELECT r.*, c.token FROM group_join_requests r
    LEFT JOIN group_invite_claims c USING(conversation_id,user_id)
    WHERE c.token IS NULL OR EXISTS (SELECT 1 FROM active_group_invites i WHERE i.token=c.token AND i.conversation_id=r.conversation_id);

CREATE TRIGGER IF NOT EXISTS discard_invite_requests BEFORE DELETE ON group_invites BEGIN
    DELETE FROM group_join_requests WHERE conversation_id=OLD.conversation_id
        AND user_id IN (SELECT user_id FROM group_invite_claims WHERE token=OLD.token);
END;
CREATE TRIGGER IF NOT EXISTS discard_spent_invite AFTER UPDATE OF uses ON group_invites
WHEN NEW.uses=NEW.max_uses BEGIN
    DELETE FROM group_invites WHERE token=NEW.token;
END;
CREATE TRIGGER IF NOT EXISTS discard_dissolved_invites AFTER INSERT ON dissolved_groups BEGIN
    DELETE FROM group_invites WHERE conversation_id=NEW.conversation_id;
END;

-- Reapplying after expiry must advance sync revision and notify moderators again.
CREATE TRIGGER IF NOT EXISTS replace_expired_group_request BEFORE INSERT ON group_join_requests
WHEN EXISTS (SELECT 1 FROM group_invite_claims c WHERE c.conversation_id=NEW.conversation_id
    AND c.user_id=NEW.user_id AND NOT EXISTS (SELECT 1 FROM active_group_invites i WHERE i.token=c.token))
BEGIN
    DELETE FROM group_join_requests WHERE conversation_id=NEW.conversation_id AND user_id=NEW.user_id;
END;
