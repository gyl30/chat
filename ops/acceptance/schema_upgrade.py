import asyncio
from contextlib import AsyncExitStack
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

from fixture import database
from isolated import chat, login, port

STORAGE = dict(
    CHAT_S3_ENDPOINT="127.0.0.1:1",
    CHAT_S3_BUCKET="isolated",
    CHAT_S3_ACCESS_KEY="local",
    CHAT_S3_SECRET_KEY="local",
    CHAT_S3_HTTPS="0",
)
VERSION = 5
READABLE = """
CREATE VIEW readable_messages AS
    SELECT id,conversation_id,sender_id,coalesce(body,chat_archive_body(archive_key,id)) AS body,
           created_at,reply_to_id,edited_at,deleted,reaction_revision,client_id,forward_source,original_sender,markdown,mention_all,content,caption FROM messages
"""


def schema(db):
    with sqlite3.connect(db) as conn:
        return dict(
            version=conn.execute("PRAGMA user_version").fetchone()[0],
            tables={
                name: {row[1]: row[2:] for row in conn.execute(f"PRAGMA table_info({name})")}
                for (name,) in conn.execute("SELECT name FROM sqlite_schema WHERE type='table'")
            },
            objects=sorted(
                (kind, name, "".join(sql.split()))
                for kind, name, sql in conn.execute("SELECT type,name,sql FROM sqlite_schema WHERE type<>'table' AND sql IS NOT NULL")
            ),
        )


def downgrade(db):
    conn = sqlite3.connect(db, isolation_level=None)
    try:
        conn.execute("BEGIN")
        added = conn.execute(
            """SELECT type,name FROM sqlite_schema WHERE (type='trigger' AND (name LIKE 'revise%' OR name LIKE 'index%' OR name LIKE 'unindex%'))
            OR name IN ('users_revision','messages_revision','readable_messages','message_index','conversation_exits','sync_state')
            ORDER BY type='trigger' DESC,type='view' DESC,type='index' DESC"""
        ).fetchall()
        assert len(added) > 20, added
        for kind, name in added:
            conn.execute(f"DROP {kind} {name}")
        for table in ("users", "conversations", "conversation_members", "messages"):
            conn.execute(f"ALTER TABLE {table} DROP COLUMN revision")
        conn.execute(READABLE)
        conn.execute("PRAGMA user_version=4")
        conn.execute("COMMIT")
    finally:
        conn.close()


async def prepare(db):
    with chat(db, STORAGE) as url:
        async with AsyncExitStack() as users:
            a = await login(users, url, "a", "a", True)
            b = await login(users, url, "b", "b", True)
            c = await login(users, url, "c", "c", True)
            await a.ok("send_friend_request", user=2)
            await b.ok("respond_friend_request", user=1, accept=True)
            direct = (await a.ok("open_direct_conversation", user=2))["conversation"]
            group = (await a.ok("create_group", title="升级前的群", members=[2]))["conversation"]
            texts = ["归档的旧消息", "升级前的消息", "Mixed CASE 内容", "撤回的内容"]
            ids = [
                (await b.ok("send_message", conversation=direct, text=text, client_id=index))["id"]
                for index, text in enumerate(texts, 1)
            ]
            await b.ok("delete_message", conversation=direct, message=ids[3])
            token = (await a.ok("create_group_invite", conversation=group))["token"]
            await c.ok("join_group", token=token)
            await c.ok("send_message", conversation=group, text="离开前的消息", client_id=1)
            await c.ok("leave_group", conversation=group)
            await a.ok("send_message", conversation=group, text="群里的消息", client_id=1)
            await a.ok("set_message_reaction", conversation=direct, message=ids[1], emoji="👍")
            before = await a.conversations(), (await a.ok("get_messages", conversation=direct))["messages"]
    return direct, group, ids, before


def without_revision(rows):
    if isinstance(rows, list):
        return [without_revision(row) for row in rows]
    if isinstance(rows, dict):
        return {key: without_revision(value) for key, value in rows.items() if key != "revision"}
    return rows


async def check(db, direct, group, ids, before):
    states = []
    for attempt in range(2):
        with chat(db, STORAGE) as url:
            async with AsyncExitStack() as users:
                a = await login(users, url, "a", "a")
                b = await login(users, url, "b", "b")
                c = await login(users, url, "c", "c")
                state = await a.ok("sync", since=0)
                states.append((state["epoch"], state["revision"]))
                if attempt == 0:
                    assert without_revision(await a.conversations()) == without_revision(before[0])
                    messages = (await a.ok("get_messages", conversation=direct))["messages"]
                    assert without_revision(messages) == without_revision(before[1])
                for query, expected in (("旧消息", [ids[0]]), ("升级前", [ids[1]]), ("mixed case", [ids[2]]), ("撤回的", [])):
                    found = (await a.ok("search_all_messages", query=query))["messages"]
                    assert [hit["id"] for hit in found] == expected, (query, found)
                    found = (await a.ok("search_messages", conversation=direct, query=query))["messages"]
                    assert [hit["id"] for hit in found] == expected, (query, found)
                cursor = state["revision"]
                assert not (await a.ok("sync", since=cursor))["conversations"]
                await c.ok("set_user_profile", nickname=f"改名 {attempt}", signature="")
                assert [person["id"] for person in (await a.ok("sync", since=cursor))["people"]] == [3]
                sent = await b.ok("send_message", conversation=group, text=f"升级后 {attempt}", client_id=20 + attempt)
                assert [entry["id"] for entry in (await a.ok("sync", since=cursor))["conversations"]] == [group]
                delta = await a.ok("get_messages", conversation=group, since=cursor)
                assert not delta["reset"] and [message["id"] for message in delta["messages"]] == [sent["id"]]
    assert states[0][0] == states[1][0] and states[0][1] < states[1][1], states


def refuse(db, version):
    with sqlite3.connect(db) as conn:
        conn.execute(f"PRAGMA user_version={version}")
    before = schema(db)
    server = os.environ.get("CHAT_TEST_SERVER", "build/server")
    result = subprocess.run(
        [server, str(port()), "8", str(db)], env=dict(os.environ, **STORAGE), capture_output=True, text=True, timeout=20
    )
    assert result.returncode != 0 and str(version) in result.stdout + result.stderr, result
    assert schema(db) == before


async def main(root):
    db = root / "chat.sqlite3"
    direct, group, ids, before = await prepare(db)
    fresh = schema(db)
    assert fresh["version"] == VERSION
    downgrade(db)
    with sqlite3.connect(db) as conn:
        conn.execute("UPDATE messages SET created_at=1736942400000 WHERE id=?", (ids[0],))
    before[1][0]["timestamp"] = 1736942400000
    admin = Path(__file__).resolve().parents[1] / "chat_admin.py"
    subprocess.run([sys.executable, str(admin), "--db", str(db), "archive", "2025-01"], check=True)
    for version in (0, 3):
        refuse(db, version)
    with sqlite3.connect(db) as conn:
        conn.execute("PRAGMA user_version=4")
    await check(db, direct, group, ids, before)
    upgraded = schema(db)
    assert upgraded == fresh, upgraded
    with database(db) as conn:
        assert conn.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
        assert not conn.execute("PRAGMA foreign_key_check").fetchall()
    print(
        "PASS a version 4 database keeps its conversations and messages, gains revisions and the search index once, "
        "including archived bodies; versions below 4 are refused without changes",
        flush=True,
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-upgrade-") as directory:
        asyncio.run(main(Path(directory)))
