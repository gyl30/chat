"""Exercise a delayed clear notification, then verify paginated Qt history after restart."""

import asyncio
from contextlib import AsyncExitStack, closing
from pathlib import Path
import sqlite3
import sys
import tempfile

from websockets.asyncio.server import serve

from desktop import Desktop, Gate, until
from isolated import Store, chat, login


async def run(root, probe):
    db = root / "chat.sqlite3"
    store = Store()
    with store.node(root / "silo") as (api, storage):
        api.create_bucket(Bucket=store.bucket)
        with chat(db, storage) as url:
            async with AsyncExitStack() as stack:
                a = await login(stack, url, "a", "a", True)
                b = await login(stack, url, "b", "b", True)
                await a.ok("send_friend_request", user=2)
                await b.ok("respond_friend_request", user=1, accept=True)
                conv = (await a.ok("open_direct_conversation", user=2))["conversation"]
                gate = Gate(url)
                proxy = await stack.enter_async_context(serve(gate.handle, "127.0.0.1", 0))
                entry = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
                ui = Desktop()

                async def post(number):
                    return (await b.ok("send_message", conversation=conv, client_id=1000 + number,
                                       text=f"分页边界 {number:03}"))["id"]

                def clear_floor():
                    with closing(sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True)) as conn:
                        return conn.execute("SELECT cleared_message_id FROM conversation_members "
                                            "WHERE conversation_id=? AND user_id=1", (conv,)).fetchone()[0]

                async def state_at(floor, newest):
                    return await ui.wait("state", lambda row: row["floor"] == floor and
                                         any(msg["id"] == newest for msg in row["rows"]))

                old = [await post(n) for n in range(60)]
                # Start at the normal latest page, rather than an initial unread anchor.
                await a.ok("mark_read", conversation=conv, message=old[-1])
                try:
                    await ui.start(probe, root, entry)
                    await ui.wait("select", lambda row: row["ok"], conv=conv)
                    await state_at(0, old[-1])
                    await ui.call("draft", text="清空跨重启保留的草稿")
                    gate.hold.add("conversation_view")
                    await a.ok("clear_history", conversation=conv, through=old[-1])
                    await gate.caught("conversation_view")
                    assert clear_floor() == old[-1]
                    newer = [await post(60)]
                    await ui.wait("state", lambda row: any(msg["id"] == newer[-1] for msg in row["rows"]))
                    await gate.release("conversation_view")
                    live = await state_at(old[-1], newer[-1])
                    assert all(m["id"] > old[-1] for m in live["rows"])
                    assert live["draft"] == "清空跨重启保留的草稿"
                    (journal,) = (root / "data").rglob("tasks.sqlite3")

                    def draft_persisted():
                        with closing(sqlite3.connect(journal.resolve().as_uri() + "?mode=ro", uri=True)) as conn:
                            return conn.execute("SELECT body FROM compose_drafts WHERE conversation=?", (conv,)).fetchall() == [
                                ("清空跨重启保留的草稿",)
                            ]

                    await until(draft_persisted, "draft committed before stopping Qt")
                    await ui.call("quit")
                    assert await asyncio.wait_for(ui.proc.wait(), 10) == 0
                    for number in range(61, 117):
                        newer.append(await post(number))
                    gate.messages.clear()
                    await ui.start(probe, root, entry, password="")
                    assert any(row["method"] == "resume_session" for row in gate.messages)
                    assert not any(row["method"] == "authenticate" for row in gate.messages)
                    await ui.wait("select", lambda row: row["ok"], conv=conv)
                    state = await ui.wait("state", lambda row: row["floor"] == old[-1] and row["rows"])
                    assert all(msg["id"] in newer for msg in state["rows"])
                    assert state["draft"] == "清空跨重启保留的草稿"
                    await ui.call("history", open=True, conv=conv)
                    first = await ui.wait("history", lambda page: page.get("count") == 50 and page["more"])
                    assert [msg["id"] for msg in first["rows"]] == newer[-50:][::-1]
                    await ui.call("history", more=True)
                    final = await ui.wait("history", lambda page: page.get("count") == len(newer) and not page["more"])
                    assert [msg["id"] for msg in final["rows"]] == newer[::-1]
                    assert clear_floor() == old[-1]
                    print(f"PASS delayed clear floor={old[-1]}, saved-session restart, pages=50+7, draft retained", flush=True)
                finally:
                    if hasattr(ui, "proc"):
                        await ui.stop()


if __name__ == "__main__":
    if len(sys.argv) != 2 or not __debug__:
        raise SystemExit("usage: clear_reconnect.py PROBE (assertions must be enabled)")
    with tempfile.TemporaryDirectory(prefix="chcc-") as path:
        asyncio.run(run(Path(path), sys.argv[1]))
