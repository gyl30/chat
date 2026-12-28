import asyncio
from contextlib import AsyncExitStack
import hashlib
from pathlib import Path
import sqlite3
import tempfile
import urllib.request

from isolated import Store, begin, chat, login, put

SCHEMA_VERSION = 4
FILE = b"legacy plain file"
IMAGE = b"\x89PNG\r\n\x1a\nlegacy image"
AUDIO = b"\x00\x00\x00\x20ftypM4A upgraded voice"

LEGACY_VIEW = """
CREATE VIEW listed_conversation_members AS
    SELECT own.* FROM conversation_members own JOIN conversations c ON c.id=own.conversation_id
    WHERE (own.hidden_at IS NULL OR c.activity>own.hidden_at)
      AND (c.kind='group' OR EXISTS(SELECT 1 FROM contacts WHERE owner_id=own.user_id AND contact_id=
          CASE WHEN c.direct_user_low=own.user_id THEN c.direct_user_high ELSE c.direct_user_low END))
"""

LEGACY_FILES = """
CREATE TABLE legacy_files (
    object_key TEXT PRIMARY KEY NOT NULL,
    uploader_id INTEGER NOT NULL REFERENCES users(id),
    upload_client_id INTEGER NOT NULL,
    filename TEXT NOT NULL CHECK (length(CAST(filename AS BLOB)) BETWEEN 1 AND 255),
    media_type TEXT NOT NULL CHECK (media_type IN ('application/octet-stream', 'image/png', 'image/jpeg')),
    size INTEGER NOT NULL CHECK (size >= 0),
    checksum TEXT NOT NULL CHECK (length(checksum) = 64),
    created_at INTEGER NOT NULL,
    UNIQUE(uploader_id, upload_client_id)
)
"""

LEGACY_ATTACHMENTS = """
CREATE TABLE legacy_attachments (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    object_key TEXT NOT NULL REFERENCES files(object_key)
)
"""


def downgrade(db):
    conn = sqlite3.connect(db, isolation_level=None)
    try:
        conn.execute("PRAGMA foreign_keys=OFF")
        conn.execute("PRAGMA legacy_alter_table=ON")
        conn.execute("BEGIN")
        conn.execute("DROP VIEW listed_conversation_members")
        conn.execute("ALTER TABLE users DROP COLUMN deleted_at")
        conn.execute(LEGACY_VIEW)
        conn.execute(LEGACY_FILES)
        conn.execute(
            "INSERT INTO legacy_files SELECT object_key,uploader_id,upload_client_id,filename,media_type,size,checksum,created_at FROM files"
        )
        conn.execute("DROP TABLE files")
        conn.execute("ALTER TABLE legacy_files RENAME TO files")
        conn.execute("ALTER TABLE attachment_uploads DROP COLUMN duration_ms")
        conn.execute("ALTER TABLE attachment_uploads DROP COLUMN waveform")
        conn.execute(LEGACY_ATTACHMENTS)
        conn.execute("INSERT INTO legacy_attachments SELECT message_id,object_key FROM message_attachments")
        conn.execute("DROP TABLE message_attachments")
        conn.execute("ALTER TABLE legacy_attachments RENAME TO message_attachments")
        conn.execute("CREATE INDEX attachments_file ON message_attachments(object_key)")
        conn.execute("PRAGMA user_version=0")
        assert conn.execute("PRAGMA foreign_key_check").fetchall() == []
        conn.execute("COMMIT")
    finally:
        conn.close()
    shape = inspect(db)
    assert shape["version"] == 0 and not any(shape[k] for k in ("deleted_at", "voice_files", "voice_uploads", "indexed_attachments")), shape


def inspect(db):
    with sqlite3.connect(db) as conn:
        files = conn.execute("SELECT sql FROM sqlite_schema WHERE name='files'").fetchone()[0]
        return dict(
            version=conn.execute("PRAGMA user_version").fetchone()[0],
            deleted_at="deleted_at" in [row[1] for row in conn.execute("PRAGMA table_info(users)")],
            voice_files="'audio/mp4'" in files and "duration_ms" in files,
            voice_uploads="duration_ms" in [row[1] for row in conn.execute("PRAGMA table_info(attachment_uploads)")],
            indexed_attachments={"conversation_id", "kind"} <= {row[1] for row in conn.execute("PRAGMA table_info(message_attachments)")}
            and conn.execute("SELECT 1 FROM sqlite_schema WHERE name='attachments_conversation'").fetchone() is not None,
            dangling=conn.execute("PRAGMA foreign_key_check").fetchall(),
        )


async def download(client, conversation, message):
    grant = await client.ok("get_attachment", conversation=conversation, message=message)
    with urllib.request.urlopen(grant["url"]) as response:
        return response.read()


async def main(root):
    store = Store()
    db = root / "chat.sqlite3"
    with store.node(root / "silo") as (s3, storage):
        s3.create_bucket(Bucket=store.bucket)
        with chat(db, storage) as url:
            async with AsyncExitStack() as users:
                a = await login(users, url, "a", "a", True)
                b = await login(users, url, "b", "b", True)
                await a.ok("send_friend_request", user=2)
                await b.ok("respond_friend_request", user=1, accept=True)
                direct = (await a.ok("open_direct_conversation", user=2))["conversation"]
                await b.ok("send_message", conversation=direct, text="升级前的消息", client_id=1)
                part = await begin(a, direct, 2, IMAGE, "legacy.png", "image/png")
                await a.ok("confirm_attachment", upload=2, number=1, etag=put(part["url"], IMAGE))
                image = (await a.ok("finish_attachment", upload=2))["id"]
                part = await begin(a, direct, 3, FILE, "legacy.bin")
                await a.ok("confirm_attachment", upload=3, number=1, etag=put(part["url"], FILE))
                plain = (await a.ok("finish_attachment", upload=3))["id"]
        fresh = inspect(db)
        assert fresh["version"] == SCHEMA_VERSION and fresh["voice_files"] and fresh["voice_uploads"] and fresh["indexed_attachments"], fresh
        downgrade(db)
        for attempt in range(2):
            with chat(db, storage) as url:
                async with AsyncExitStack() as users:
                    a = await login(users, url, "a", "a")
                    b = await login(users, url, "b", "b")
                    listed = [c["id"] for c in (await a.ok("get_conversations"))["conversations"]]
                    assert direct in listed, listed
                    if attempt == 0:
                        channel = await a.ok("create_channel", title="升级后的频道")
                        await b.ok("subscribe_channel", **channel)
                        await a.ok("send_message", **channel, client_id=20, text="频道内容")
                    else:
                        assert channel["conversation"] in listed
                        rows = (await b.ok("get_messages", **channel))["messages"]
                        assert [item["text"] for item in rows] == ["频道内容"]
                    assert await download(b, direct, image) == IMAGE
                    old = next(m for m in (await b.ok("get_messages", conversation=direct))["messages"] if m["id"] == image)
                    assert old["attachment"]["voice"] is None, old
                    ident = 10 + attempt
                    part = await a.ok(
                        "begin_attachment",
                        conversation=direct,
                        client_id=ident,
                        size=len(AUDIO),
                        filename="voice.m4a",
                        media_type="audio/mp4",
                        checksum=hashlib.sha256(AUDIO).hexdigest(),
                        voice=dict(duration_ms=2500, waveform="0a1b2c"),
                    )
                    await a.ok("confirm_attachment", upload=ident, number=1, etag=put(part["url"], AUDIO))
                    sent = await a.ok("finish_attachment", upload=ident)
                    assert sent["attachment"]["voice"] == dict(duration_ms=2500, waveform="0a1b2c"), sent
                    assert await download(b, direct, sent["id"]) == AUDIO
                    for category, expected in (("images", [image]), ("files", [plain])):
                        found = [m["id"] for m in (await b.ok("get_messages", conversation=direct, category=category))["messages"]]
                        assert found == expected, (category, found)
            upgraded = inspect(db)
            assert upgraded == dict(
                version=SCHEMA_VERSION, deleted_at=True, voice_files=True, voice_uploads=True, indexed_attachments=True, dangling=[]
            ), upgraded
        with chat(db, storage) as url:
            async with AsyncExitStack() as users:
                b = await login(users, url, "b", "b")
                assert (await b.ok("delete_account", password="pass")) == {"deleted": True}
                a = await login(users, url, "a", "a")
                listed = [c["id"] for c in (await a.ok("get_conversations"))["conversations"]]
                assert direct in listed, "direct chat with a deleted account stays listed after the view upgrade"
    print(
        "PASS a version 0 database gains deleted_at, the rebuilt voice-capable files table, attachments indexed by conversation and kind "
        "and user_version 4 on startup, idempotently; legacy attachments stay downloadable and categorized, and voice messages can be sent",
        flush=True,
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-upgrade-") as directory:
        asyncio.run(main(Path(directory)))
