import asyncio
from contextlib import AsyncExitStack
from pathlib import Path
import sys
import tempfile

from desktop import Desktop
from isolated import chat, login

PEERS = ["test10", "张三", "Bob", "test2", "阿明", "alice", "test1"]


def ordered(names, *expected):
    positions = [names.index(name) for name in expected]
    assert positions == sorted(positions), (expected, names)


async def run(root, probe):
    env = dict(
        CHAT_S3_ENDPOINT="127.0.0.1:1",
        CHAT_S3_BUCKET="isolated",
        CHAT_S3_ACCESS_KEY="test",
        CHAT_S3_SECRET_KEY="isolated",
        CHAT_S3_HTTPS="0",
    )
    with chat(root / "ordering.sqlite3", env) as url:
        async with AsyncExitStack() as stack:
            a = await login(stack, url, "a", "a", True)
            for uid, name in enumerate(PEERS, start=2):
                async with AsyncExitStack() as session:
                    peer = await login(session, url, name, "e", True)
                    await a.ok("send_friend_request", user=uid)
                    await peer.ok("respond_friend_request", user=1, accept=True)
            for name in ("组10", "Beta", "组2", "alpha"):
                await a.ok("create_friend_group", name=name)

            found = [u["username"] for u in (await a.ok("search_users", query="test"))["users"]]
            assert found == ["test1", "test2", "test10"], found
            listed = [u["username"] for u in (await a.ok("get_contacts"))["users"]]
            ordered(listed, "test1", "test2", "test10")
            ordered(listed, "alice", "Bob")
            print("PASS server orders names naturally", flush=True)

            ui = Desktop()
            await ui.start(probe, root, url)
            stack.push_async_callback(ui.stop)
            state = await ui.wait("contacts", lambda r: len(r["names"]) == len(PEERS))
            names = state["names"]
            ordered(names, "test1", "test2", "test10")
            ordered(names, "alice", "Bob")
            ordered(names, "阿明", "张三")
            groups = state["groupOrder"]
            ordered(groups, "组2", "组10")
            ordered(groups, "alpha", "Beta")

            await ui.call("add_contact", open=True)
            await ui.wait("add_contact", lambda r: r["open"])
            typed = await ui.call("add_contact", text="test")
            await asyncio.sleep(0.8)
            assert not (await ui.call("add_contact"))["results"], typed
            await ui.call("add_contact", enter=True)
            result = await ui.wait("add_contact", lambda r: r["results"] == 3)
            assert result["found"] == ["test1", "test2", "test10"], result
            assert result["height"] == max(360, min(720, result["windowHeight"] * 4 // 5)), result
            await ui.call("add_contact", close=True)
            print("PASS Qt lists use natural order; user search runs on Enter only", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-ordering-") as tmp:
        asyncio.run(run(Path(tmp), sys.argv[1]))
