import argparse
import asyncio
import os
from contextlib import asynccontextmanager
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from websockets.asyncio.server import serve

from desktop import Gate, until
from draft_sync import server_draft
from fixture import fixture
from isolated_x11 import run_x11
from ui_capture import require_xvfb
from ui_targets import CONTROLS, check_theme, xdo


@asynccontextmanager
async def session(home, gate, binary, *, server=None, username=None):
    env = dict(os.environ, HOME=home, CHAT_DISABLE_DESKTOP_NOTIFICATIONS="1",
               CHAT_DISABLE_SYSTEM_TRAY="1", XMODIFIERS="@im=none", PULSE_SERVER="unix:/nonexistent")
    gate.messages.clear()
    args = [server] if server else []
    process = await asyncio.create_subprocess_exec(binary, *args, env=env)

    def window():
        if process.returncode is not None:
            raise RuntimeError(f"{binary} 提前退出 {process.returncode}")
        try:
            return xdo("search", "--onlyvisible", "--pid", process.pid).splitlines()[0]
        except (subprocess.CalledProcessError, IndexError):
            return None

    async def click(point):
        xdo("mousemove", "--window", win, *point, "click", 1)
        await asyncio.sleep(0.4)

    def requested(method):
        return any(r["method"] == method for r in gate.messages)

    try:
        win = await until(window, "没有登录窗口")
        xdo("windowfocus", win)
        await asyncio.sleep(0.8)
        check_theme(win, "dark", ("canvas", "surface", "accent"))
        await click(CONTROLS.username)
        if username:
            xdo("key", "ctrl+a")
            xdo("type", username)
        xdo("key", "Tab")
        await asyncio.sleep(0.2)
        xdo("type", "--delay", 55, "pass")
        xdo("key", "Return")
        await until(lambda: requested("sync"), f"{binary} 没有使用上次的账号和地址登录")
        await asyncio.sleep(0.9)
        win = await until(window, "没有聊天窗口")
        xdo("windowfocus", win)
        await click(CONTROLS.group)
        await until(lambda: requested("get_messages"), "没有打开会话")
        await click(CONTROLS.composer)
        yield click
    finally:
        if process.returncode is None:
            process.terminate()
            try:
                await asyncio.wait_for(process.wait(), 5)
            except asyncio.TimeoutError:
                process.kill()
                await process.wait()


async def run(qt, iced, home):
    require_xvfb()
    settings = Path(os.environ["XDG_CONFIG_HOME"]) / "chat" / "chat_qt.conf"
    settings.parent.mkdir(parents=True)
    settings.write_text("[appearance]\nmode=dark\n[chat]\nsend_key=ctrl_enter\n")
    async with fixture() as (_, _, peer, owner, direct, _):
        await peer.ok("send_message", conversation=direct, text="start", client_id=1)
        gate = Gate(f"ws://127.0.0.1:{owner.ws.remote_address[1]}/ws")

        async def saved(account, expected):
            async def matches():
                return await server_draft(account, direct) == expected

            await until(matches, f"服务端草稿未更新到 {expected!r}")

        async with serve(gate.handle, "127.0.0.1", 0) as proxy:
            url = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
            async with session(home, gate, qt, server=url, username="b") as click:
                xdo("type", "--delay", 55, "first")
                await click((1107, 734))
                await click((939, 479))
                await click((819, 520))
                await saved(owner, "first🐶")
            async with session(home, gate, iced) as click:
                xdo("key", "ctrl+End", "Return")
                xdo("type", "--delay", 55, "second")
                await click((1107, 734))
                await click((819, 520))
                await saved(owner, "first🐶\nsecond🐶")
            async with session(home, gate, iced, username="a"):
                xdo("type", "--delay", 55, "private")
                await saved(peer, "private")
                assert await server_draft(owner, direct) == "first🐶\nsecond🐶"
            async with session(home, gate, qt):
                xdo("key", "ctrl+Return")
                await saved(owner, "")
                assert await server_draft(peer, direct) == "private"
                messages = (await peer.ok("get_messages", conversation=direct))["messages"]
                assert [m["text"] for m in messages if m["from"] == 2] == ["first🐶\nsecond🐶"]
        print("PASS Qt → Iced → Qt 沿用账号、服务地址、深色主题、最近表情和发送键，草稿接续、账号隔离、发送并清空")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="在同一临时用户目录下交替运行 Qt 与 Iced")
    parser.add_argument("--qt", type=Path, default="build/qt/client")
    parser.add_argument("--iced", type=Path, default="target/release/chat-desktop")
    parser.add_argument("--server", type=Path, default="target/debug/chat-server")
    args = parser.parse_args()
    if not __debug__:
        parser.error("验收需要启用 Python 断言")
    if {name for _, name in socket.if_nameindex()} != {"lo"}:
        os.execvp("unshare", ["unshare", "--user", "--map-current-user", "--net", "--keep-caps",
                              "sh", "-ec", 'ip link set lo up && exec "$@"', "sh", sys.executable,
                              "-B", __file__, *sys.argv[1:]])
    os.environ["CHAT_TEST_SERVER"] = str(args.server.resolve())
    with tempfile.TemporaryDirectory() as root:
        sys.exit(run_x11(Path(root), "import asyncio, ui_switch; asyncio.run(ui_switch.run(*sys.argv[1:]))",
                        args.qt.resolve(), args.iced.resolve(), root))
