import argparse
import os
from pathlib import Path
import socket
import sys
import tempfile

from isolated_x11 import run_x11

DEFAULT_CASES = ("topics", "poll", "menus", "bot")
CASES = DEFAULT_CASES + (
    "overlays", "history", "motion", "idle", "selection", "rich", "reply", "keyboard", "sidebar-search", "posting",
    "receipts", "desktop", "offline", "pin", "sending", "typing", "preview", "picture-send",
)


def exercise(binary, case, screenshots, history_rounds=None, restart_server=None):
    if screenshots:
        screenshots.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as home:
        if case == "bot":
            return run_x11(Path(home), "import asyncio, ui_bot_commands; asyncio.run(ui_bot_commands.run(*sys.argv[1:]))",
                           binary, home, screenshots or "")
        args = ["--screenshots", screenshots] if screenshots else []
        if case == "sending" and restart_server:
            args.extend(["--restart-server", restart_server.resolve()])
        if case == "history" and history_rounds is not None:
            args.insert(0, str(history_rounds))
        return run_x11(Path(home), "import runpy; runpy.run_module('ui_targets', run_name='__main__', alter_sys=True)",
                       binary, "--xvfb", f"--check-{case}", *args)


def compare_case(folder):
    from ui_pixels import compare

    names = sorted({path.name for path in folder.glob("*/*.png")})
    if not names:
        raise ValueError(f"{folder} 没有截图")
    passed = True
    for name in names:
        window = compare(folder / "qt" / name, folder / "iced" / name, {})["window"]
        print(f"{folder.name}/{name} 差异像素 {window['changed']}/{window['pixels']}")
        passed &= window["changed"] == 0
    return passed


def main():
    parser = argparse.ArgumentParser(description="在隔离的回环网络、Xvfb 和 D-Bus 中验收 Qt 和 Iced 的桌面操作")
    parser.add_argument("--qt", type=Path, default="build/qt/client")
    parser.add_argument("--iced", type=Path, default="target/release/chat-desktop")
    parser.add_argument("--server", type=Path, default="target/debug/chat-server")
    parser.add_argument("--restart-server", type=Path, help="在 sending 场景断线后换用指定服务端")
    parser.add_argument("--case", choices=CASES, action="append", help="可重复指定，默认执行群话题、投票、菜单和 Bot")
    parser.add_argument("--history-rounds", type=int, help="配合 --case history 指定连续滚动轮数，默认一轮")
    parser.add_argument("--output", type=Path, help="在新目录保留分步截图")
    parser.add_argument("--pixels", action="store_true", help="额外严格逐像素比较，差异非零时退出 1")
    args = parser.parse_args()
    if args.restart_server and "sending" not in (args.case or ()):
        parser.error("--restart-server 需要指定 --case sending")
    if args.history_rounds is not None and (args.history_rounds < 1 or "history" not in (args.case or ())):
        parser.error("--history-rounds 需要指定 --case history，轮数须为正整数")
    if not __debug__:
        parser.error("验收需要启用 Python 断言")
    for binary in (args.qt, args.iced, args.server, args.restart_server):
        if binary and (not binary.is_file() or not os.access(binary, os.X_OK)):
            parser.error(f"无法执行 {binary}")
    if args.output and args.output.exists():
        parser.error(f"输出目录已存在 {args.output}")
    if {name for _, name in socket.if_nameindex()} != {"lo"}:
        os.execvp("unshare", ["unshare", "--user", "--map-current-user", "--net", "--keep-caps",
                              "sh", "-ec", 'ip link set lo up && exec "$@"', "sh", sys.executable,
                              "-B", __file__, *sys.argv[1:]])
    os.environ["CHAT_TEST_SERVER"] = str(args.server.resolve())
    failures = []
    capture_errors = []
    identical = True
    with tempfile.TemporaryDirectory() as tmp:
        root = args.output.resolve() if args.output else Path(tmp)
        for case in dict.fromkeys(args.case or DEFAULT_CASES):
            passed = True
            for name, binary in (("qt", args.qt), ("iced", args.iced)):
                print(f"检查 {case}/{name}", flush=True)
                screenshots = root / case / name if args.output or args.pixels else None
                if exercise(binary.resolve(), case, screenshots, args.history_rounds, args.restart_server):
                    failures.append(f"{case}/{name}")
                    passed = False
            if passed and args.pixels:
                try:
                    identical &= compare_case(root / case)
                except (OSError, ValueError) as error:
                    capture_errors.append(f"{case} {error}")
    if failures:
        print("功能验收失败", *failures, file=sys.stderr)
    else:
        print("双端功能验收通过")
    for error in capture_errors:
        print("截图比对失败", error, file=sys.stderr)
    if failures or capture_errors:
        return 2
    return 0 if identical else 1


if __name__ == "__main__":
    sys.exit(main())
