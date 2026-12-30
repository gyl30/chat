import asyncio
from pathlib import Path
import sys
import tempfile

from websockets.asyncio.server import serve

from desktop import Desktop, Gate, until
from fixture import fixture


async def run(root, probe):
    async with fixture() as (_, _, account, peer, direct, _):
        host, port = peer.ws.remote_address[:2]
        gate = Gate(f"ws://{host}:{port}/ws")
        room = (await peer.ok("create_group", title="常用会话", members=[1]))["conversation"]
        leaving = (await peer.ok("create_group", title="将被移出", members=[1]))["conversation"]
        sent = 0

        async def post(conversation, text):
            nonlocal sent
            sent += 1
            return (await peer.ok("send_message", conversation=conversation, text=text, client_id=9000 + sent))["id"]

        history = [await post(room, f"记录 {number}\n" + "正文\n" * 6) for number in range(40)]
        await account.ok("mark_read", conversation=room, message=history[-1])
        proxy = await serve(gate.handle, "127.0.0.1", 0)
        entry = proxy.sockets[0].getsockname()[1]
        url = f"ws://127.0.0.1:{entry}/ws"
        ui = Desktop()

        def requests(method):
            return [packet["params"] for packet in gate.messages if packet["method"] == method]

        async def listed(conversation, check):
            def shown(state):
                return next((item for item in state["rooms"] if item["id"] == conversation and check(item)), None)

            return shown(await ui.wait("filter", shown))

        async def opened(conversation, last):
            await ui.wait("select", lambda r: r["ok"], conv=conversation)
            return await ui.wait("state", lambda s: s["conv"] == conversation and s["rows"] and s["rows"][-1]["id"] == last)

        await ui.start(probe, root, url)
        try:
            await opened(room, history[-1])
            await ui.wait("reading", lambda r: r["ready"])
            await ui.wait("select", lambda r: r["ok"], conv=direct)
            await ui.wait("reading", lambda r: r["ready"])
            await asyncio.sleep(0.5)
            gate.messages.clear()
            for number in range(20):
                history.append(await post(room, f"后台消息 {number}"))
            shown = await listed(room, lambda item: item["last"] == history[-1])
            assert shown["unread"] == 20 and shown["text"].endswith("后台消息 19"), shown
            order = [item["id"] for item in (await ui.call("filter"))["rooms"]]
            assert order[0] == room, order
            await asyncio.sleep(0.5)
            assert not gate.messages, gate.messages
            print("PASS 20 background messages update the list without a request", flush=True)

            gate.hold.add("get_messages")
            await ui.wait("select", lambda r: r["ok"], conv=room)
            await gate.caught("get_messages")
            assert requests("get_messages")[-1]["since"] > 0, requests("get_messages")
            first = await ui.call("state")
            assert first["rows"][-1]["id"] == history[-1], first["rows"][-1:]
            assert not (await ui.call("reading"))["ready"] and not requests("mark_read")
            await ui.call("reading", inspect=history[20], atY=-7)
            await gate.release("get_messages")
            settled = await ui.wait("reading", lambda r: r["ready"])
            assert (settled["topId"], settled["offset"]) == (history[20], -7), settled
            await ui.call("reading", bottom=True)
            await until(lambda: requests("mark_read"), "read after the refresh")
            await listed(room, lambda item: item["unread"] == 0)
            print("PASS stored page shows before the reply, scrolling during the refresh is kept, reads wait for it", flush=True)

            await ui.call("quit")
            assert await asyncio.wait_for(ui.proc.wait(), 10) == 0
            proxy.close()
            await proxy.wait_closed()
            await peer.ok("edit_message", conversation=room, message=history[-2], text="离线期间修改")
            await peer.ok("remove_group_member", conversation=leaving, user=1)
            await ui.launch(probe, root, url)
            await ui.call("login", user="a", password="")
            await ui.wait("state", lambda s: s["user"] == 1)
            stored = {item["id"] for item in (await ui.wait("filter", lambda s: s["rooms"]))["rooms"]}
            assert stored == {room, leaving, direct}, stored
            offline = await opened(room, history[-1])
            assert offline["rows"][-2]["text"] == "后台消息 18", offline["rows"][-2]
            assert (await ui.call("login_state"))["reconnecting"]
            await ui.call("reading", older=True)
            await ui.wait("reading", lambda r: r["first"] == history[0] and r["oldestLoaded"])
            print("PASS a saved login shows the stored list, messages and older pages without a server", flush=True)

            gate.messages.clear()
            history.append(await post(room, "离线期间新增"))
            proxy = await serve(gate.handle, "127.0.0.1", entry)
            await ui.wait("login_state", lambda s: not s["reconnecting"])
            online = await ui.wait("state", lambda s: s["rows"][-1]["id"] == history[-1])
            assert any(row["text"] == "离线期间修改" for row in online["rows"])
            await ui.wait("filter", lambda s: {item["id"] for item in s["rooms"]} == {room, direct})
            assert requests("sync")[0]["since"] > 0 and not requests("authenticate"), gate.messages
            print("PASS reconnect applies only changes, edits and a lost membership included", flush=True)
        finally:
            await ui.stop()
            proxy.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-local-copy-") as home:
        asyncio.run(run(Path(home), sys.argv[1]))
