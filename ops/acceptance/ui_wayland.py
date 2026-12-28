import argparse
import asyncio
from contextlib import suppress
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile

from websockets.asyncio.server import serve

from desktop import Gate, until
from fixture import fixture
from isolated_x11 import run_x11
from ui_targets import LAYOUTS, xdo


async def exercise(name, process, gate, writer, group, screenshots):
    def requested(method, **fields):
        if process.returncode is not None:
            raise RuntimeError(f"{name} 提前退出 {process.returncode}")
        return any(r["method"] == method and all(r["params"].get(k) == v for k, v in fields.items())
                   for r in gate.messages)

    def output():
        tree = subprocess.check_output(["xwininfo", "-root", "-children"], text=True, timeout=4)
        return next((line.split()[0] for line in tree.splitlines() if "1024x768+" in line), None)

    win = await until(output, "找不到 Cage 的 1024×768 输出窗口")
    xdo("windowfocus", win)

    async def capture(stage):
        await asyncio.sleep(.6)
        if screenshots:
            subprocess.run(["import", "-window", win, str(Path(screenshots) / f"{name}-{stage}.png")],
                           check=True, timeout=8)

    async def click(point):
        xdo("mousemove", "--window", win, *point, "click", 1)
        await asyncio.sleep(.25)

    controls = LAYOUTS[name]
    await asyncio.sleep(1.8)
    await capture("login")
    if controls.username:
        await click((190, 320) if name == "iced" else controls.username)
    xdo("type", "b")
    if name == "iced":
        await click((190, 376))
    else:
        xdo("key", "Tab")
    await asyncio.sleep(.3)
    xdo("type", "--delay", 65, "pass")
    if name == "iced":
        await click((220, 460))
    else:
        xdo("key", "Return")
    await capture("authenticated")
    await until(lambda: requested("get_conversations"), "登录失败")
    await asyncio.sleep(1)
    await capture("rooms")
    await click((110, 151) if name in {"gtk", "tauri", "dioxus", "cxx-qt"} else controls.group)
    await until(lambda: requested("get_messages", conversation=group), "打开群聊失败")
    await capture("group")
    await click((440, 737) if name in {"tauri", "dioxus", "cxx-qt", "iced"} else controls.composer)
    xdo("type", "--delay", 55, "wayland")
    await capture("composing")
    xdo("key", "Return")
    await until(lambda: requested("send_message", conversation=group, text="wayland"), "发送失败")

    async def delivered():
        rows = (await writer.ok("get_messages", conversation=group))["messages"]
        return any(m["from"] == 2 and m["text"] == "wayland" for m in rows)

    await until(delivered, "对方未收到完整消息")
    await capture("sent")
    print(f"PASS {name} Wayland 原生登录、打开群聊、键盘发送及对方读回")


def launch(pid_file, binary, url):
    assert os.environ.get("WAYLAND_DISPLAY") and not os.environ.get("DISPLAY")
    Path(pid_file).write_text(str(os.getpid()))
    os.execl(binary, binary, url)


async def run(name, binary, screenshots):
    async with fixture() as (_, _, writer, reader, _, _):
        group = (await reader.ok("create_group", title="产品设计", members=[1]))["conversation"]
        await writer.ok("send_message", conversation=group, client_id=1, text="下午好")
        gate = Gate(f"ws://127.0.0.1:{writer.ws.remote_address[1]}/ws")
        async with serve(gate.handle, "127.0.0.1", 0) as proxy:
            url = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
            env = dict(os.environ, WLR_BACKENDS="x11", WLR_RENDERER="pixman", XDG_SESSION_TYPE="wayland",
                       GDK_BACKEND="wayland", QT_QPA_PLATFORM="wayland", QT_QUICK_BACKEND="software",
                       SLINT_BACKEND="winit-software", WEBKIT_DISABLE_DMABUF_RENDERER="1",
                       CHAT_DISABLE_DESKTOP_NOTIFICATIONS="1", CHAT_DISABLE_SYSTEM_TRAY="1",
                       PULSE_SERVER="unix:/nonexistent")
            pid_file = Path(env["XDG_RUNTIME_DIR"]) / "client.pid"
            process = await asyncio.create_subprocess_exec(
                "cage", "--", "env", "-u", "DISPLAY", sys.executable, "-c",
                "import sys; sys.path.insert(0, sys.argv[1]); from ui_wayland import launch; launch(*sys.argv[2:])",
                str(Path(__file__).resolve().parent), str(pid_file), binary, url, env=env, start_new_session=True)
            try:
                await exercise(name, process, gate, writer, group, screenshots)
            finally:
                if process.returncode is None:
                    if pid_file.exists():
                        with suppress(ProcessLookupError):
                            pid = int(pid_file.read_text())
                            if pid > 1 and os.getpgid(pid) == process.pid:
                                os.kill(pid, signal.SIGTERM)
                    try:
                        await asyncio.wait_for(process.wait(), 4)
                    except asyncio.TimeoutError:
                        os.killpg(process.pid, signal.SIGKILL)
                        await process.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="在独立 Cage 合成器下验证原生 Wayland 客户端")
    parser.add_argument("name", choices=LAYOUTS)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    if args.screenshots:
        args.screenshots.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="chat-wayland-") as tmp:
        raise SystemExit(run_x11(
            Path(tmp), "from ui_wayland import asyncio, run; asyncio.run(run(*sys.argv[1:]))",
            args.name, args.binary.resolve(), args.screenshots or ""))
