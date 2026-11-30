"""Exercise the staged unread workload with separate live Qt clients."""

import asyncio
from contextlib import closing
from pathlib import Path
import sqlite3
import sys
import tempfile
import time

from desktop import Desktop
from fixture import fixture
from soak_unread import UNREAD_CYCLES, UNREAD_ROLES, UNREAD_TITLE, reconcile_unread, unread_plan, unread_slot


async def run(probe):
    async with fixture() as (db, _login, a, _b, direct, _pid):
        from soak_sidebar import FOLDER_NAME

        group = (await a.ok("create_group", title=UNREAD_TITLE, members=[2]))["conversation"]
        await _b.ok("create_conversation_folder", name=FOLDER_NAME)
        folder = (await _b.ok("get_conversations"))["folders"][0]["id"]
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        plan = unread_plan([{"actor": UNREAD_ROLES[role], "user": user, "unread_group": group, "unread_folder": folder}
                            for role, user in (("writer", 1), ("reader", 2))], 123)
        evidence = {}
        with tempfile.TemporaryDirectory(prefix="chat-unread-cycle-") as scratch:
            path = Path(scratch)
            writer, reader = Desktop(), Desktop()
            try:
                for ui, name, user in ((writer, "a", 1), (reader, "b", 2)):
                    await ui.start(probe, path / name, url, name, user, "pass", platform="offscreen")
                    await ui.wait("select", lambda r: r["ok"], conv=direct)
                for phase in UNREAD_CYCLES.values():
                    writing = phase in ("prefix", "unread")
                    actor = UNREAD_ROLES["writer" if writing else "reader"]

                    def record(event, **fields):
                        assert event not in evidence
                        evidence[event] = dict(actor=actor, **fields)
                        print(event, fields if event.endswith("failed") or event == "unread_jump_intent" else "", flush=True)

                    await unread_slot(writer if writing else reader, plan, phase, record, time.monotonic() + 16)
                with closing(sqlite3.connect(db)) as conn:
                    messages, issues = reconcile_unread(conn, plan, evidence)
                assert len(messages) == 52 and not issues, (sorted(evidence), issues)
                print("PASS Qt unread navigation, settled read watermark exact search pages (50+2) and per-user folder visibility")
            finally:
                await writer.stop()
                await reader.stop()


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1]))
