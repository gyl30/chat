import asyncio
from pathlib import Path
import sys
import tempfile

from websockets.asyncio.server import serve

from desktop import Desktop, Gate, until
from fixture import fixture


def pending(state):
    return [r["text"] for r in state["rows"] if not r["id"]]


async def run(root, probe):
    async with fixture() as (_, _, account, peer, direct, _):
        host, port = peer.ws.remote_address[:2]
        gate = Gate(f"ws://{host}:{port}/ws")
        group = (await peer.ok("create_group", title="在线会话", members=[1]))["conversation"]
        unopened = (await peer.ok("create_group", title="离线首次打开", members=[1]))["conversation"]
        anchor = (await peer.ok("send_message", conversation=direct, text="目标消息", client_id=7001))["id"]
        proxy = await serve(gate.handle, "127.0.0.1", 0)
        proxy_port = proxy.sockets[0].getsockname()[1]
        ui = Desktop()
        await ui.start(probe, root, f"ws://127.0.0.1:{proxy_port}/ws")
        try:
            await ui.wait("select", lambda r: r["ok"], conv=direct)
            await ui.wait("state", lambda s: any(r["id"] == anchor for r in s["rows"]))
            assert (await ui.call("reply_to", id=anchor))["reply"]
            await ui.call("draft", text="离线回复草稿")
            await ui.wait("select", lambda r: r["ok"], conv=group)
            await ui.wait("state", lambda s: s["conv"] == group)
            proxy.close()
            await proxy.wait_closed()
            await ui.wait("login_state", lambda s: s["reconnecting"])
            assert (await ui.call("state"))["emojiEnabled"]

            await ui.wait("select", lambda r: r["ok"], conv=direct)
            offline = await ui.wait("state", lambda s: s["conv"] == direct and s["reply"])
            assert offline["draft"] == "离线回复草稿" and offline["sendEnabled"], offline
            await ui.call("send")
            await ui.wait("state", lambda s: pending(s) == ["离线回复草稿"] and not s["reply"])

            await ui.wait("select", lambda r: r["ok"], conv=unopened)
            await ui.wait("state", lambda s: s["conv"] == unopened)
            await ui.call("send", text="首次打开的离线消息")
            await ui.wait("state", lambda s: pending(s) == ["首次打开的离线消息"])

            proxy = await serve(gate.handle, "127.0.0.1", proxy_port)

            async def delivered(conversation, text):
                rows = (await account.ok("get_messages", conversation=conversation))["messages"]
                return next((m for m in rows if m["text"] == text), None)

            await until(lambda: delivered(unopened, "首次打开的离线消息"), "unopened conversation delivery")
            await until(lambda: delivered(direct, "离线回复草稿"), "offline reply delivery")
            reply = await delivered(direct, "离线回复草稿")
            assert reply["reply"]["id"] == anchor, reply
            await ui.wait("state", lambda s: not pending(s) and "首次打开的离线消息" in [r["text"] for r in s["rows"]])
            print(
                "PASS offline reply draft stays sendable, first offline message is visible, emoji works offline, both deliver after reconnect",
                flush=True,
            )
        finally:
            await ui.stop()
            proxy.close()


with tempfile.TemporaryDirectory() as home:
    asyncio.run(run(Path(home), sys.argv[1]))
