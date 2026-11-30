"""Verify mention/reaction using two actual Qt clients and a separate SQLite read."""
import asyncio
from contextlib import closing
from pathlib import Path
import sqlite3
import sys
import tempfile
import time

from desktop import Desktop
from fixture import fixture
from soak_signals import SIGNAL_PEER, SIGNAL_WRITER, reconcile_signals, signal_slot


async def run(probe):
    async with fixture() as (db, _login, a, _b, _direct, _pid):
        group = (await a.ok("create_group", title="提及与回应", members=[2]))["conversation"]
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        with tempfile.TemporaryDirectory(prefix="chat-soak-signals-") as scratch:
            root = Path(scratch)
            actor, peer = Desktop(), Desktop()
            plan = {"group": group, "writer": {"actor": SIGNAL_WRITER, "user": 1},
                    "peer": {"actor": SIGNAL_PEER, "user": 2, "name": "b"}, "body": "@b "}
            evidence = {}

            def record_for(number):
                def record(event, **fields):
                    assert event not in evidence
                    evidence[event] = dict(actor=number, **fields)
                return record

            try:
                for client, name, user in ((actor, "a", 1), (peer, "b", 2)):
                    await client.start(probe, root / name, url, name, user, "pass", platform="offscreen")
                    await client.wait("select", lambda r: r["ok"], conv=group)
                deadline = time.monotonic() + 18
                await asyncio.gather(signal_slot(actor, plan, True, record_for(SIGNAL_WRITER), deadline),
                                     signal_slot(peer, plan, False, record_for(SIGNAL_PEER), deadline))
                with closing(sqlite3.connect(db)) as conn:
                    message, issues = reconcile_signals(conn, plan, evidence)
                assert message and not issues, (evidence, issues)
                print("PASS Qt mention and recipient reaction: both natural models and exact SQLite relations")
            finally:
                await actor.stop()
                await peer.stop()


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1]))
