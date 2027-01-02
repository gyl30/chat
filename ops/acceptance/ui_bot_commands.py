import asyncio
import os
from pathlib import Path
import subprocess

from websockets.asyncio.server import serve

from bots import get
from desktop import Gate, until
from fixture import fixture
from ui_capture import require_xvfb
from ui_targets import CONTROLS, xdo


async def exercise(process, received, private, group, inbox, screenshots):
    def window():
        if process.returncode is not None:
            raise RuntimeError(f"客户端提前退出，退出码 {process.returncode}")
        try:
            return xdo("search", "--onlyvisible", "--pid", process.pid).splitlines()[0]
        except (subprocess.CalledProcessError, IndexError):
            return None

    async def click(point):
        xdo("mousemove", "--window", win, *point, "click", 1)
        await asyncio.sleep(0.3)

    async def type_text(text):
        xdo("type", "--delay", 55, text)
        await asyncio.sleep(0.3)

    def command_row():
        return subprocess.check_output(
            ["import", "-window", win, "-crop", "120x32+343+669", "-depth", "8", "rgb:-"], timeout=5
        )

    async def open_room(index, room):
        x, y = CONTROLS.group
        await click((x, y + 66 * index))
        await until(lambda: room in received, f"未打开会话 {room}")
        await click(CONTROLS.composer)
        return command_row()

    async def complete(prefix, empty, *, click_candidate=False):
        await type_text(prefix)
        await until(lambda: command_row() != empty, f"没有显示 {prefix} 的候选项")
        if screenshots:
            stage = "group" if prefix.startswith("@") else prefix[1:]
            target = Path(screenshots) / f"bot-{stage}.png"
            subprocess.run(["import", "-window", win, str(target)], check=True, timeout=8)
        if click_candidate:
            await click((380, 685))
        else:
            xdo("key", "Tab")
        await until(lambda: command_row() == empty, f"未完成 {prefix} 补全")

    expected = []

    async def send(room, text):
        assert inbox() == expected, "补全不应自动发消息"
        xdo("key", "Return")
        expected.append((room, text))

        def delivered():
            actual = inbox()
            return actual if len(actual) >= len(expected) else None

        actual = await until(delivered, f"Bot 没有收到 {text}")
        assert actual == expected, actual

    win = await until(window, "找不到登录窗口")
    xdo("windowfocus", win)
    await asyncio.sleep(0.6)
    await click(CONTROLS.username)
    await type_text("b")
    xdo("key", "Tab")
    await asyncio.sleep(0.3)
    await type_text("pass")
    xdo("key", "Return")
    await until(lambda: "sync" in received, "登录后未同步")
    await asyncio.sleep(0.6)
    win = await until(window, "找不到会话窗口")
    xdo("windowfocus", win)

    empty = await open_room(0, private)
    await complete("/sta", empty)
    await send(private, "/status")
    await complete("/inb", empty)
    await send(private, "/inbox")
    await complete("/app", empty, click_candidate=True)
    await type_text("42")
    await send(private, "/approve 42")
    await complete("/rej", empty)
    await type_text("43")
    await send(private, "/reject 43")

    await complete("/mer", empty)
    await type_text("44")
    await send(private, "/merge 44")

    empty = await open_room(1, group)
    await complete("@sdk_bot /sta", empty)
    await send(group, "@sdk_bot /status")
    await complete("@sdk_bot @other_bot /sta", empty)
    await send(group, "@sdk_bot @other_bot /status")
    await complete("@sdk_bot @other_bot /au", empty)
    await type_text("other_bot check")
    await send(group, "@sdk_bot @other_bot /auto other_bot check")
    for verb in ("pause", "resume"):
        await complete("@sdk_bot /" + verb[:3], empty)
        await type_text("45")
        await send(group, f"@sdk_bot /{verb} 45")
    for prefix in ("app", "rej", "mer"):
        await type_text("@sdk_bot /")
        await until(lambda: command_row() != empty, "群内提及 Bot 后未显示指令列表")
        await type_text(prefix)
        await until(lambda: command_row() == empty, f"群聊不应显示 /{prefix} 的候选项")
        xdo("key", "ctrl+a", "BackSpace")
        await asyncio.sleep(0.2)
    assert inbox() == expected, "群聊中输入审批前缀不应自动发送消息"


async def run(binary, home, screenshots):
    require_xvfb()
    async with fixture() as (_, _, peer, owner, _, _):
        issued = await owner.ok("create_bot", name="助手")
        private = issued["bot"]["conversation"]
        group = (await owner.ok("create_group", title="开发", members=[1]))["conversation"]
        await owner.ok("set_bot_binding", bot_id=issued["bot"]["id"], conversation=group,
                       alias="sdk_bot", can_send=True, can_receive=True, can_upload=False)
        other = await owner.ok("create_bot", name="助手二")
        await owner.ok("set_bot_binding", bot_id=other["bot"]["id"], conversation=group,
                       alias="other_bot", can_send=True, can_receive=True, can_upload=False)
        await peer.ok("send_message", conversation=group, client_id=1, text="群聊")
        seed = await owner.ok("send_message", conversation=private, client_id=2, text="私聊")
        host = f"127.0.0.1:{owner.ws.remote_address[1]}"
        url = f"http://{host}/api/v1/bot/getUpdates?scope=all&offset={seed['id'] + 1}"

        def inbox():
            messages = [row["message"] for row in get(url, issued["token"])["updates"]]
            return [(m["conversation"], m["text"].strip()) for m in messages]

        received = set()

        def record(method, response):
            if "result" not in response:
                return
            if method == "sync":
                received.add("sync")
            if method == "get_messages":
                received.update(m["conversation"] for m in response["result"]["messages"])

        gate = Gate(f"ws://{host}/ws")
        gate.transform = record
        async with serve(gate.handle, "127.0.0.1", 0) as proxy:
            target = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
            env = dict(os.environ, HOME=home, CHAT_DISABLE_DESKTOP_NOTIFICATIONS="1",
                       CHAT_DISABLE_SYSTEM_TRAY="1", XMODIFIERS="@im=none", PULSE_SERVER="unix:/nonexistent")
            process = await asyncio.create_subprocess_exec(binary, target, env=env)
            try:
                await exercise(process, received, private, group, inbox, screenshots)
            finally:
                if process.returncode is None:
                    process.terminate()
                    try:
                        await asyncio.wait_for(process.wait(), 5)
                    except asyncio.TimeoutError:
                        process.kill()
                        await process.wait()
    print("PASS Bot 私聊 Tab 和点击补全、群聊别名和审批过滤、Bot 收件箱读回")
