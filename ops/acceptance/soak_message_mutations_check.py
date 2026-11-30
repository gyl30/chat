"""Focused edit/withdraw check using two real Qt clients and a SQLite snapshot."""

import asyncio
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import time

from desktop import Desktop
from fixture import fixture
from soak_interactions import text_digest
from soak_message_mutations import mutate_message


def record(event, **fields):
    print(json.dumps(dict(event=event, **fields), ensure_ascii=False), flush=True)


async def run(probe):
    async with fixture() as (db, _login, api, _other, direct, _pid):
        url = f"ws://127.0.0.1:{api.ws.remote_address[1]}/ws"
        with tempfile.TemporaryDirectory(prefix="chat-mutations-") as directory:
            root = Path(directory)
            actor, peer = Desktop(), Desktop()
            try:
                for client, name, user in ((actor, "a", 1), (peer, "b", 2)):
                    await client.start(probe, root / name, url, name, user, "pass", platform="offscreen")
                    assert (await client.call("select", conv=direct))["ok"]
                original, edited = "修改之前 🧪", "修改之后，正文不变成第二条消息 ✅"
                original_hash, edited_hash = map(text_digest, (original, edited))
                record("send_intent", conversation=direct, sender=1, sha256=original_hash)
                await actor.call("draft", text=original)
                assert (await actor.call("send"))["enabled"]
                state = await peer.wait("soak_state", lambda s: any(r["sha256"] == original_hash for r in s["rows"]))
                message = next(r["id"] for r in state["rows"] if r["sha256"] == original_hash)
                await actor.wait("soak_state", lambda s: any(r["id"] == message for r in s["rows"]))
                record("edit_intent", conversation=direct, message=message, before=original_hash, after=edited_hash)
                assert await mutate_message(actor, message, "edit", time.monotonic() + 15, text=edited)
                state = await peer.wait("soak_state", lambda s: any(r["id"] == message and r["sha256"] == edited_hash for r in s["rows"]))
                record("edit_peer", message=message, sha256=next(r["sha256"] for r in state["rows"] if r["id"] == message))
                with closing(sqlite3.connect(db)) as conn:
                    row = conn.execute("SELECT sender_id,conversation_id,body,edited_at,deleted FROM messages WHERE id=?", (message,)).fetchone()
                    assert row[:3] == (1, direct, edited) and row[3] and not row[4]
                record("withdraw_intent", conversation=direct, message=message, sha256=edited_hash)
                assert await mutate_message(actor, message, "withdraw", time.monotonic() + 15)
                for client, label in ((peer, "withdraw_peer"), (actor, "withdraw_writer")):
                    state = await client.wait("soak_state", lambda s: any(r["id"] == message and r["deleted"] for r in s["rows"]))
                    record(label, message=message, deleted=next(r["deleted"] for r in state["rows"] if r["id"] == message))
                with closing(sqlite3.connect(db)) as conn:
                    row = conn.execute("SELECT sender_id,conversation_id,body,deleted FROM messages WHERE id=?", (message,)).fetchone()
                    assert row == (1, direct, "", 1)
                    assert conn.execute("SELECT count(*) FROM messages WHERE conversation_id=?", (direct,)).fetchone() == (1,)
                print("PASS Qt writer/peer edit and withdrawal, stable message ID, natural model and SQLite checks")
            finally:
                await actor.stop()
                await peer.stop()


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1]))
