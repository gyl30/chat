import asyncio
import contextlib
import json
import os
from pathlib import Path
import socket
import sqlite3
import tempfile

from websockets.asyncio.client import connect


class Client:
    def __init__(self, ws):
        self.ws = ws
        self.ident = 0
        self.events = []

    async def ask(self, method, **params):
        self.ident += 1
        await self.ws.send(json.dumps(dict(jsonrpc="2.0", id=self.ident, method=method, params=params)))
        while True:
            response = json.loads(await asyncio.wait_for(self.ws.recv(), 60))
            if response.get("id") == self.ident:
                return response
            self.events.append(response)

    async def ok(self, method, **params):
        response = await self.ask(method, **params)
        assert "error" not in response, (method, response)
        return response["result"]

    async def conversations(self, hidden=False):
        entries = {}
        since, more = 0, True
        while more:
            page = await self.ok("sync", since=since)
            entries.update((entry["id"], entry) for entry in page["conversations"])
            for removed in page["removed"]:
                entries.pop(removed, None)
            since, more = page["revision"], page["more"]
        listed = [entry for entry in entries.values() if hidden or not entry["hidden"]]
        return sorted(listed, key=lambda entry: (entry["pinned"], entry["activity"], entry["id"]), reverse=True)

    async def folders(self):
        return (await self.ok("sync", since=0))["folders"]


def search_tokens(text):
    if text is None:
        return None
    lowered = "".join(character.lower()[:1] for character in text)
    return " ".join(dict.fromkeys(f"{ord(a):x}x{ord(b):x}" for a, b in zip(lowered, lowered[1:])))


def database(path):
    def archived(_key, _message):
        raise ValueError("archived bodies are not available here")

    conn = sqlite3.connect(path)
    conn.create_function("chat_search_tokens", 1, search_tokens, deterministic=True)
    conn.create_function("chat_archive_body", 2, archived)
    return conn


@contextlib.asynccontextmanager
async def fixture(binary=None, stderr=None, *, storage=None, max_queue=16, bind=None):
    async with restartable_fixture(binary, stderr, storage=storage, max_queue=max_queue, bind=bind) as (session, _):
        yield session


@contextlib.asynccontextmanager
async def restartable_fixture(binary=None, stderr=None, *, storage=None, max_queue=16, bind=None):
    with tempfile.TemporaryDirectory(prefix="chat-accept-") as directory:
        db = Path(directory) / "chat.sqlite"
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        url = f"ws://127.0.0.1:{port}/ws"
        env = dict(
            os.environ,
            CHAT_S3_ENDPOINT="127.0.0.1:1",
            CHAT_S3_BUCKET="isolated",
            CHAT_S3_ACCESS_KEY="local",
            CHAT_S3_SECRET_KEY="local",
            CHAT_S3_HTTPS="0",
        )
        if storage is not None:
            env.update(storage)

        server = None

        async def stop():
            if server is not None and server.returncode is None:
                server.terminate()
                code = await asyncio.wait_for(server.wait(), 10)
                assert code == 0 or (os.name == "nt" and code == 1), code

        async def restart(next_binary=None):
            nonlocal server
            await stop()
            server = await asyncio.create_subprocess_exec(
                next_binary or binary or os.environ.get("CHAT_TEST_SERVER", "build/server"),
                *(("--bind", bind) if bind else ()),
                str(port), "16", str(db), env=env, stdout=asyncio.subprocess.DEVNULL, stderr=stderr,
            )
            for _ in range(200):
                try:
                    async with connect(url):
                        return
                except OSError:
                    if server.returncode is not None:
                        raise RuntimeError("server exited during startup")
                    await asyncio.sleep(0.025)
            raise TimeoutError("server did not start")

        try:
            await restart()
            async with contextlib.AsyncExitStack() as stack:

                async def login(name, device, register=False):
                    client = Client(await stack.enter_async_context(connect(url, max_queue=max_queue)))
                    if register:
                        await client.ok("register", username=name, password="pass")
                    result = await client.ok("authenticate", username=name, password="pass", device_secret=device * 64)
                    assert result["authenticated"]
                    return client

                a = await login("a", "a", True)
                b = await login("b", "b", True)
                await a.ok("send_friend_request", user=2)
                await b.ok("respond_friend_request", user=1, accept=True)
                direct = (await a.ok("open_direct_conversation", user=2))["conversation"]
                yield (db, login, a, b, direct, server.pid), restart
        finally:
            await stop()
