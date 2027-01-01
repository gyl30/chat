import asyncio
from contextlib import AsyncExitStack, closing
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile

from isolated import chat, login, port

STORAGE = dict(
    CHAT_S3_ENDPOINT="127.0.0.1:1",
    CHAT_S3_BUCKET="isolated",
    CHAT_S3_ACCESS_KEY="local",
    CHAT_S3_SECRET_KEY="local",
    CHAT_S3_HTTPS="0",
)


def content(db):
    with closing(sqlite3.connect(db)) as conn, conn:
        return conn.execute("PRAGMA user_version").fetchone()[0], list(conn.iterdump())


def refuse(db, version):
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute(f"PRAGMA user_version={version}")
    before = content(db)
    server = os.environ.get("CHAT_TEST_SERVER", "build/server")
    result = subprocess.run(
        [server, str(port()), "8", str(db)], env=dict(os.environ, **STORAGE), capture_output=True, text=True, timeout=20
    )
    output = result.stdout + result.stderr
    assert result.returncode != 0 and f"version {version}, reset the database" in output, result
    assert content(db) == before


async def seed_message(url):
    async with AsyncExitStack() as stack:
        owner = await login(stack, url, "a", "a", True)
        channel = await owner.ok("create_channel", title="迁移")
        await owner.ok("send_message", conversation=channel["conversation"], text="保留历史", client_id=1)


def check_conversation_index(db):
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.executescript("""
            DROP INDEX messages_conversation_covering;
            CREATE INDEX messages_conversation_idx ON messages(conversation_id, id DESC);
        """)
    versions = []
    for _ in range(2):
        with chat(db, STORAGE):
            pass
        with closing(sqlite3.connect(db)) as conn:
            versions.append(conn.execute("PRAGMA schema_version").fetchone()[0])
            assert conn.execute("SELECT body FROM messages WHERE client_id=1").fetchall() == [("保留历史",)]
            keys = conn.execute("PRAGMA index_xinfo(messages_conversation_covering)").fetchall()
            assert [(key[2], key[3]) for key in keys if key[5]] == [
                ("conversation_id", 0), ("id", 1), ("sender_id", 0), ("deleted", 0)
            ], keys
            assert not conn.execute("PRAGMA index_info(messages_conversation_idx)").fetchall()
            plan = conn.execute("""
                EXPLAIN QUERY PLAN SELECT count(*) FROM (
                    SELECT 1 FROM messages WHERE conversation_id=? AND deleted=0
                    AND id>? AND sender_id<>? LIMIT 999
                )
            """, (1, 0, 1))
            assert any("COVERING INDEX messages_conversation_covering" in row[3] for row in plan)
    assert versions[0] == versions[1], versions
    print("PASS legacy conversation index upgraded once, unread count uses covering index")


def main(root):
    db = root / "chat.sqlite3"
    with chat(db, STORAGE) as url:
        asyncio.run(seed_message(url))
    check_conversation_index(db)
    current, _ = content(db)
    for version in (0, current - 1, current + 1):
        refuse(db, version)
    with closing(sqlite3.connect(db)) as conn, conn:
        conn.execute(f"PRAGMA user_version={current}")
    with chat(db, STORAGE):
        pass
    print("PASS databases of another schema version are refused without changes")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-schema-") as directory:
        main(Path(directory))
