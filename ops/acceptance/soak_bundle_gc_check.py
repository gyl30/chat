"""Reproduce the late peer entry into a group with an already withdrawn bundle."""

import asyncio
from pathlib import Path
import sys
import tempfile
import time

from desktop import Desktop, until
from fixture import fixture
from soak_bundle import BUNDLE_SLOT, bundle_gc_slot, own_bundle
from soak_interactions import visit_latest


async def run(probe):
    async with fixture() as (_db, _login, writer, _peer, source, _pid):
        target = (await writer.ok("create_group", title="合并撤回复验", members=[2]))["conversation"]
        ids = [(await writer.ok("send_message", conversation=source, text=f"源消息 {i}", client_id=i))["id"] for i in (101, 102)]
        mid = (await writer.ok("send_message", conversation=target, bundle=ids, client_id=103))["id"]
        url = f"ws://127.0.0.1:{writer.ws.remote_address[1]}/ws"
        with tempfile.TemporaryDirectory(prefix="chat-bundle-gc-") as scratch:
            peer = Desktop()
            await peer.start(probe, Path(scratch), url, "b", 2, "pass", platform="offscreen")
            try:
                plan = {"target": target, "writer": {"user": 1}}
                assert await visit_latest(peer, target, time.monotonic() + 8)
                row = await own_bundle(peer, plan, time.monotonic() + 4)
                assert row and row["id"] == mid
                await peer.call("select", conv=source)
                await writer.ok("delete_message", conversation=target, message=mid)
                assert await visit_latest(peer, target, time.monotonic() + 8)

                async def tombstone():
                    return any(r["id"] == mid and r["deleted"] for r in (await peer.call("soak_state"))["rows"])

                await until(tombstone, "withdrawn bundle shown upon normal group entry")
                assert await own_bundle(peer, plan, time.monotonic() + 0.5) is None
                await peer.call("select", conv=source)
                records = []
                await bundle_gc_slot(peer, plan, BUNDLE_SLOT["peer"], row["id"],
                                     lambda event, **fields: records.append((event, fields)), time.monotonic() + 8)
                assert records == [("bundle_gc_peer", {"message": mid})], records
                print("PASS late Qt group entry: implicit live-only lookup misses tombstone, previously observed ID captures it")
            finally:
                await peer.stop()


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1]))
