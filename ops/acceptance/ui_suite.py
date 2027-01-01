import argparse
import os
from pathlib import Path
import socket
import sys
import tempfile

from isolated_x11 import run_x11

CASES = ("topics", "poll", "menus", "bot")


def exercise(binary, case, screenshots):
    if screenshots:
        screenshots.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as home:
        if case == "bot":
            return run_x11(Path(home), "import asyncio, ui_bot_commands; asyncio.run(ui_bot_commands.run(*sys.argv[1:]))",
                           binary, home, screenshots or "")
        args = ["--screenshots", screenshots] if screenshots else []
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
    parser = argparse.ArgumentParser(description="在隔离的回环网络、Xvfb 和 D-Bus 中验收桌面端群聊及 Bot 操作")
    parser.add_argument("--qt", type=Path, default="build/qt/client")
    parser.add_argument("--iced", type=Path, default="target/release/chat-desktop")
    parser.add_argument("--server", type=Path, default="target/debug/chat-server")
    parser.add_argument("--case", choices=CASES, action="append", help="可重复指定，默认执行全部")
    parser.add_argument("--output", type=Path, help="在新目录保留分步截图")
    parser.add_argument("--pixels", action="store_true", help="额外严格逐像素比较，差异非零时退出 1")
    args = parser.parse_args()
    if not __debug__:
        parser.error("验收需要启用 Python 断言")
    for binary in (args.qt, args.iced, args.server):
        if not binary.is_file() or not os.access(binary, os.X_OK):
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
        for case in dict.fromkeys(args.case or CASES):
            passed = True
            for name, binary in (("qt", args.qt), ("iced", args.iced)):
                print(f"检查 {case}/{name}", flush=True)
                screenshots = root / case / name if args.output or args.pixels else None
                if exercise(binary.resolve(), case, screenshots):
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
