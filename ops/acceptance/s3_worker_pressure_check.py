"""Real Silo regression: a local download signature must not share the HTTP queue."""

import argparse
import asyncio
from contextlib import AsyncExitStack
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event, Lock
from urllib.request import urlopen

from websockets.asyncio.client import connect

from fixture import Client
from isolated import Store, begin, chat, put
from s3_transport import direct, proxy


class HoldCompletion:
    def __init__(self):
        self.arm = Event()
        self.release = Event()
        self.started = Event()
        self.lock = Lock()
        self.heads = 0

    def __call__(self, method, path):
        if method != "HEAD" or not self.arm.is_set():
            return
        with self.lock:
            self.heads += 1
            if self.heads == 2:
                self.started.set()
        if not self.release.wait(16):
            raise TimeoutError("attachment completion barrier was not released")


async def prepare(sender, conversation, ident, body):
    part = await begin(sender, conversation, ident, body, f"task-{ident}.bin")
    tag = await asyncio.to_thread(put, part["url"], body)
    await sender.ok("confirm_attachment", upload=ident, number=part["number"], etag=tag)


def download(url):
    with urlopen(url, timeout=4) as response:
        return response.read()


async def verify(root, pending):
    store = Store()
    barrier = HoldCompletion()
    with store.node(root / "silo") as (_, storage):
        with proxy(storage, before_forward=barrier) as (env, _, _, *_), chat(root / "chat.sqlite", env, connection_slots=pending + 8) as url:
            async with AsyncExitStack() as stack:
                sender, conversation = await direct(stack, url)
                payload = b"real stored bytes while the attachment queue is full"
                await prepare(sender, conversation, 100, payload)
                stored = await sender.ok("finish_attachment", upload=100)
                clients = []
                for idx in range(pending + 3):
                    rpc = Client(await stack.enter_async_context(connect(url)))
                    assert (await rpc.ok("authenticate", username="a", password="pass", device_secret=f"{256+idx:064x}"))["authenticated"]
                    await prepare(rpc, conversation, 101 + idx, payload)
                    clients.append(rpc)
                barrier.arm.set()
                tasks = []
                try:
                    for idx, rpc in enumerate(clients[:-1]):
                        tasks.append(asyncio.create_task(rpc.ok("finish_attachment", upload=101 + idx)))
                        if idx == 1:
                            assert await asyncio.to_thread(barrier.started.wait, 4), "two active object workers did not arrive"
                    # Two stopped workers plus the known pending budget occupy the HTTP queue.
                    await asyncio.sleep(0.4)
                    probe = await asyncio.wait_for(clients[-1].ask("finish_attachment", upload=103 + pending), 4)
                    assert probe.get("error", {}).get("message") == "Multipart completion failed", "HTTP queue did not demonstrably reject overflow"
                    reply = await asyncio.wait_for(sender.ask("get_attachment", conversation=conversation, message=stored["id"]), 4)
                    assert "error" not in reply, "download authorization/signing was rejected by a blocked object HTTP queue"
                    assert await asyncio.to_thread(download, reply["result"]["url"]) == payload
                finally:
                    barrier.release.set()
                    outcomes = await asyncio.gather(*tasks, return_exceptions=True)
                assert all(isinstance(result, dict) and result.get("id") for result in outcomes), outcomes
                await clients[-1].ok("finish_attachment", upload=103 + pending)
    print("PASS real Silo: observed full HTTP queue, independent authorized download, and all uploads complete after release")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--pending", type=int, choices=(8, 32), default=32)
    args = cli.parse_args()
    with TemporaryDirectory(prefix="chat-s3-worker-") as folder:
        asyncio.run(verify(Path(folder), args.pending))
