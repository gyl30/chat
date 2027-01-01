import argparse
import asyncio
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

from PIL import Image
from websockets.asyncio.server import serve

from desktop import Gate, until
from fixture import fixture
from isolated_x11 import run_x11
from ui_capture import require_xvfb
from ui_pixels import compare
from ui_targets import CONTROLS, THEMES, check_theme, xdo


def layout(theme):
    source = Path(__file__).resolve().parents[2] / "qt" / "themes"
    metrics = json.loads((source / "metrics.json").read_text(encoding="utf-8"))
    spec = json.loads((source / f"{THEMES[theme]}.json").read_text(encoding="utf-8"))
    overrides = spec.get("metrics", {})
    bar = overrides.get("title_bar", metrics["title_bar"])["height"]
    panel = overrides.get("sidebar", metrics["sidebar"])
    left, top, _, _ = panel["header_margins"]
    center = panel["menu_button"] // 2
    menu = (left + center, bar + top + center)
    width = metrics["sidebar"]["width"]
    sidebar = (0, bar, width, 760)
    content = (width + 1, bar, 1180, 760)
    header = (width + 1, bar, 1180, bar + 58)
    window = dict(title=(0, 0, 1180, bar), sidebar=sidebar, separator=(width, bar, width + 1, 760))
    return menu, {
        "login": dict(title=(0, 0, 380, bar), logo=(130, 90, 250, 204), username=(40, 204, 340, 255),
                      password=(40, 255, 340, 308), submit=(40, 318, 340, 394), register=(40, 394, 340, 445)),
        "main": dict(window, empty=content),
        "room": dict(window, header=header, messages=(width + 1, bar + 58, 1180, 705),
                     composer=(width + 1, 705, 1180, 760)),
        "channel": dict(window, header=header, posts=(width + 1, bar + 58, 1180, 705),
                        footer=(width + 1, 705, 1180, 760)),
        "drawer": dict(title=window["title"], menu=sidebar, overlay=content),
    }


async def seed(writer, reader):
    channel = (await writer.ok("create_channel", title="项目公告"))["conversation"]
    await reader.ok("subscribe_channel", conversation=channel)
    group = (await reader.ok("create_group", title="产品设计", members=[1]))["conversation"]
    posts = [
        (writer, channel, "周五下午三点发布。"),
        (writer, channel, "**构建步骤**\n```sh\ncargo build --release\n```"),
        (writer, group, "下午一起评审新版界面吧。"),
        (reader, group, "好，我带上评审清单。"),
        (writer, group, "**评审清单**\n- 会话列表\n- 聊天记录\n- 消息输入框"),
    ]
    latest = {}
    for index, (author, room, text) in enumerate(posts, 1):
        message = await author.ok("send_message", conversation=room, client_id=index, text=text,
                                  markdown=text.startswith("**"))
        latest[room] = message["id"]
    for room, last in latest.items():
        await reader.ok("mark_read", conversation=room, message=last)
    return {"room": latest[group], "channel": latest[channel]}


async def drive(process, received, messages, directory, app, menu):
    def window():
        if process.returncode is not None:
            raise RuntimeError(f"{app} 提前退出，退出码 {process.returncode}")
        try:
            return xdo("search", "--onlyvisible", "--pid", process.pid).splitlines()[0]
        except (subprocess.CalledProcessError, IndexError):
            return None

    async def capture(scene):
        win = await until(window, f"{app} 没有可见窗口")
        xdo("windowmove", win, 0, 0, "windowfocus", win, "mousemove", 1270, 890)
        await asyncio.sleep(0.65)
        target = directory / f"{scene}.{app}.png"
        subprocess.run(["import", "-window", win, str(target)], timeout=8, check=True)
        if scene == "room":
            check_theme(win, directory.name, ("chat_sidebar", "bubble_in"))
        return win

    win = await capture("login")
    xdo("mousemove", "--window", win, *CONTROLS.username, "click", 1)
    await asyncio.sleep(0.3)
    xdo("type", "--delay", 55, "b")
    await asyncio.sleep(0.2)
    xdo("key", "Tab")
    await asyncio.sleep(0.25)
    xdo("type", "--delay", 55, "pass")
    await asyncio.sleep(0.3)
    xdo("key", "Return")
    await until(lambda: "sync" in received, f"{app} 登录后未同步")
    win = await capture("main")
    x, y = CONTROLS.group
    for row, scene in enumerate(messages):
        xdo("mousemove", "--window", win, x, y + 66 * row, "click", 1)
        await until(lambda: scene in received, f"{app} 未收到 {scene} 的最新消息")
        await capture(scene)
    xdo("mousemove", "--window", win, *menu, "click", 1)
    await capture("drawer")
    with Image.open(directory / f"channel.{app}.png") as before, Image.open(directory / f"drawer.{app}.png") as after:
        point = (800, 560)
        if before.convert("RGB").getpixel(point) == after.convert("RGB").getpixel(point):
            raise ValueError(f"{directory.name}/{app} 打开菜单后聊天背景未变暗")


async def capture_client(binary, app, directory, url, messages, menu):
    received = set()

    def record(method, response):
        if "result" not in response:
            return
        if method == "sync":
            received.add("sync")
        if method == "get_messages":
            ids = {item["id"] for item in response["result"]["messages"]}
            received.update(scene for scene, last in messages.items() if last in ids)

    gate = Gate(url)
    gate.transform = record
    async with serve(gate.handle, "127.0.0.1", 0) as proxy:
        with tempfile.TemporaryDirectory() as home:
            settings = Path(home) / ("chat" if app == "qt" else "chat-rust")
            settings.mkdir()
            if app == "qt":
                (settings / "chat_qt.conf").write_text(f"[appearance]\nmode={directory.name}\n")
            else:
                (settings / "appearance.json").write_text(json.dumps(directory.name))
            env = dict(os.environ, HOME=home, XDG_DATA_HOME=home, XDG_CONFIG_HOME=home, XDG_CACHE_HOME=home,
                       CHAT_DISABLE_DESKTOP_NOTIFICATIONS="1", CHAT_DISABLE_SYSTEM_TRAY="1",
                       XMODIFIERS="@im=none", PULSE_SERVER="unix:/nonexistent")
            target = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
            process = await asyncio.create_subprocess_exec(binary, target, env=env, stdout=subprocess.DEVNULL)
            try:
                await drive(process, received, messages, directory, app, menu)
            finally:
                if process.returncode is None:
                    process.terminate()
                    try:
                        await asyncio.wait_for(process.wait(), 5)
                    except asyncio.TimeoutError:
                        process.kill()
                        await process.wait()


def report(directory, scene, regions):
    qt, iced = [directory / f"{scene}.{app}.png" for app in ("qt", "iced")]
    with Image.open(qt) as left, Image.open(iced) as right:
        pair = Image.new("RGB", (left.width + right.width, max(left.height, right.height)))
        pair.paste(left)
        pair.paste(right, (left.width, 0))
        pair.save(directory / f"{scene}.pair.png")
    return dict(theme=directory.name, scene=scene, regions=compare(qt, iced, regions))


async def run(output, qt, iced, server, *themes):
    require_xvfb()
    passed = True
    with (Path(output) / "report.jsonl").open("x", encoding="utf-8") as results:
        for theme in themes:
            directory = Path(output) / theme
            directory.mkdir()
            menu, scenes = layout(theme)
            async with fixture(server) as (_, _, writer, reader, _, _):
                messages = await seed(writer, reader)
                url = f"ws://127.0.0.1:{writer.ws.remote_address[1]}/ws"
                await capture_client(qt, "qt", directory, url, messages, menu)
                await capture_client(iced, "iced", directory, url, messages, menu)
            for scene, regions in scenes.items():
                row = report(directory, scene, regions)
                print(json.dumps(row), file=results, flush=True)
                window = row["regions"]["window"]
                print(f"{theme}/{scene} 差异像素 {window['changed']}/{window['pixels']}", flush=True)
                passed &= window["changed"] == 0
    return 0 if passed else 1


def capture_all(*args):
    try:
        return asyncio.run(run(*args))
    except (AssertionError, OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        print(f"截图验收失败，{error}", file=sys.stderr)
        return 2


def main():
    parser = argparse.ArgumentParser(
        description="在独立 Xvfb 和回环网络中比较 Qt 和 Rust 桌面端。严格逐像素比较，存在差异退出 1。",
        epilog="依赖 Linux、unshare、ip、Xvfb、xauth、dbus-run-session、xdotool、ImageMagick 和 Python 的 "
               "Pillow、websockets、boto3。每套主题分别保存登录、主界面、群聊、频道和菜单截图。并排图左侧为 Qt。",
    )
    parser.add_argument("output", type=Path, help="新的输出目录，保存原图、并排图和 report.jsonl")
    parser.add_argument("--qt", type=Path, default="build/qt/client")
    parser.add_argument("--iced", type=Path, default="target/debug/chat-desktop")
    parser.add_argument("--server", type=Path, default="target/debug/chat-server")
    parser.add_argument("--theme", action="append", choices=THEMES, help="可重复指定，默认检查全部主题")
    args = parser.parse_args()
    binaries = [args.qt.resolve(), args.iced.resolve(), args.server.resolve()]
    for path in binaries:
        if not path.is_file() or not os.access(path, os.X_OK):
            parser.error(f"无法执行 {path}")
    if args.output.exists():
        parser.error(f"输出目录已存在 {args.output}")
    if {name for _, name in socket.if_nameindex()} != {"lo"}:
        os.execvp("unshare", ["unshare", "--user", "--map-current-user", "--net", "--keep-caps",
                              "sh", "-ec", 'ip link set lo up && exec "$@"', "sh", sys.executable,
                              "-B", __file__, *sys.argv[1:]])
    args.output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as root:
        return run_x11(Path(root), "from ui_themes import capture_all; sys.exit(capture_all(*sys.argv[1:]))",
                       args.output, *binaries, *dict.fromkeys(args.theme or THEMES))


if __name__ == "__main__":
    raise SystemExit(main())
