import asyncio
from pathlib import Path
import sys
import tempfile

from websockets.asyncio.server import serve

from desktop import Desktop, Gate
from fixture import fixture


def shown(*names):
    def check(result):
        assert not result["detached"], result
        return sorted(result["visible"]) == sorted(names)

    return check


async def run(root, probe):
    async with fixture() as (_, _, _, peer, direct, _):
        host, port = peer.ws.remote_address[:2]
        gate = Gate(f"ws://{host}:{port}/ws")
        group = (await peer.ok("create_group", title="窗口层级", members=[1]))["conversation"]
        async with serve(gate.handle, "127.0.0.1", 0) as proxy:
            entry = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
            ui = Desktop()
            await ui.start(probe, root, entry)
            try:

                async def member_over_group():
                    await ui.wait("select", lambda r: r["ok"], conv=group)
                    await ui.call("group", id=group)
                    await ui.wait("windows", shown("groupDialog"))
                    await ui.call("windows", member=2, name="b")
                    await ui.wait("windows", shown("groupDialog", "profileDialog"))

                await member_over_group()
                await ui.call("windows", message=True)
                await ui.wait("windows", shown())
                await ui.wait("state", lambda s: s["conv"] == direct)

                await member_over_group()
                await ui.call("logout")
                await ui.wait("windows", shown())
                await ui.wait("login_state", lambda s: s["user"] == 0)
                await ui.call("login", user="a")

                await ui.wait("select", lambda r: r["ok"], conv=group)
                await ui.call("windows", settings=True)
                await ui.wait("windows", lambda r: r.get("devicesEnabled") is True)
                await ui.call("contacts", selfProfile=True)
                await ui.wait("windows", lambda r: r.get("bookmarksEnabled") is True)
                proxy.close()
                await ui.wait(
                    "windows",
                    lambda r: r.get("bookmarksEnabled") is False and r.get("devicesEnabled") is False,
                )
                await ui.call("logout")
                await ui.wait("windows", shown())
                await ui.wait("login_state", lambda s: s["user"] == 0)
                print(
                    "PASS member chat closes group details, login page closes nested windows, offline disables devices and bookmarks",
                    flush=True,
                )
            finally:
                await ui.stop()


with tempfile.TemporaryDirectory() as home:
    asyncio.run(run(Path(home), sys.argv[1]))
