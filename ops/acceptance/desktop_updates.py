import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import resource
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

from isolated import chat
from isolated_x11 import run_x11
from ui_capture import require_xvfb


@contextmanager
def running(command):
    with subprocess.Popen(command, start_new_session=True) as proc:
        try:
            yield proc
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGTERM)
                proc.wait(timeout=5)


def wait(proc, condition):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        assert proc.poll() is None, proc.returncode
        if condition():
            return
        time.sleep(0.1)
    raise TimeoutError(proc.args)


def exercise(root, updater, server, qt, iced):
    require_xvfb()
    assert {name for _, name in socket.if_nameindex()} == {"lo"}
    root = Path(root)
    feed = root / "feed"
    feed.mkdir()
    os.environ.update(HOME=str(root), CHAT_DISABLE_DESKTOP_NOTIFICATIONS="1",
                      CHAT_DISABLE_SYSTEM_TRAY="1", PULSE_SERVER="unix:/nonexistent")
    launcher = root / "chat"
    shutil.copy2(Path(__file__).resolve().parents[1] / "chat", launcher)
    (root / "chat-update").symlink_to(updater)
    command = [updater, "--root", root]
    public = root / "public"
    private = root / "private"

    def cli(*args, fail=False):
        result = subprocess.run([*command, *args], capture_output=True, text=True, timeout=30)
        assert (result.returncode != 0) == fail, (args, result.stdout, result.stderr)
        return result.stdout

    def publish(client, version, path):
        themes = ["--themes", Path(__file__).resolve().parents[2] / "qt/themes"] if client == "qt" else []
        cli("publish", client, "--version", str(version), "--binary", path,
            "--private", private, "--dir", feed, *themes)

    def status(client):
        return json.loads(cli("status", client))

    def script(name, body):
        path = root / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)
        return path

    cli("keygen", "--private", private, "--public", public)
    assert private.stat().st_mode & 0o077 == 0
    cli("keygen", "--private", private, "--public", public, fail=True)
    storage = dict(CHAT_S3_ENDPOINT="127.0.0.1:1", CHAT_S3_BUCKET="isolated",
                   CHAT_S3_ACCESS_KEY="local", CHAT_S3_SECRET_KEY="local", CHAT_S3_HTTPS="0",
                   CHAT_UPDATE_DIR=str(feed))
    with chat(root / "chat.sqlite", storage, server=server) as url:
        origin = url.replace("ws://", "http://").removesuffix("/ws")
        for client, name, binary in (("qt", "chat-qt", qt), ("iced", "chat-desktop", iced)):
            script(name, 'echo "baseline $1"\nif [ "$1" = hold ]; then exec sleep 30; fi')
            language = "cpp" if client == "qt" else "rust"
            desktop = [launcher, "desktop", language]
            assert subprocess.check_output([*desktop, "two words"], text=True) == "baseline two words\n"
            cli("init", language, "--version", "1", "--server", origin, "--public", public)
            assert status(language) == status(client)
            publish(client, 2, binary)
            cli("check", client)
            assert status(client)["pending"] is None
            if client == "iced":
                def limit_write():
                    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
                    resource.setrlimit(resource.RLIMIT_FSIZE, (4096, 4096))

                interrupted = subprocess.run([*command, "stage", client], preexec_fn=limit_write, timeout=20)
                assert interrupted.returncode == -signal.SIGXFSZ
                assert status(client)["pending"] is None
                assert status(client)["highest"] == 1
            with running([*desktop, "hold"]) as proc:
                wait(proc, lambda: status(client)["pending"] == 2)
                assert status(client)["active"] == 1
            with running([*desktop, url]) as proc:
                wait(proc, lambda: status(client)["active"] == 2)
                visible = subprocess.check_output(["xdotool", "search", "--onlyvisible", "--name", "Chat"])
                assert visible.strip()
                assert status(client)["previous"] == 1
                cli("rollback", client)
                assert proc.poll() is None
                assert (root / ".updates" / name / "v2" / name).exists()
                assert status(client)["active"] == 1
            cli("stage", client)
            assert status(client)["pending"] is None
            print(client, "后台下载、窗口确认、手动回退通过", flush=True)

        manifest = next(feed.glob("iced-*.json"))
        old = manifest.read_bytes()
        bad = script("bad", "exit 42")
        publish("iced", 3, bad)
        signed = manifest.read_bytes()
        forged = json.loads(signed)
        forged["signature"] = "AAAA"
        manifest.write_text(json.dumps(forged))
        cli("stage", "iced", fail=True)
        manifest.write_bytes(signed)
        artifact = feed / (hashlib.sha256(bad.read_bytes()).hexdigest() + ".bin")
        for broken in (b"short", b"x" * bad.stat().st_size):
            artifact.write_bytes(broken)
            cli("stage", "iced", fail=True)
            assert status("iced")["highest"] == 2
        cache = root / "artifacts"
        cache.mkdir()
        local = cache / artifact.name
        local.write_bytes(b"x" * bad.stat().st_size)
        cli("stage", "iced", "--artifacts", cache, fail=True)
        assert status("iced")["highest"] == 2
        local.write_bytes(bad.read_bytes())
        cli("stage", "iced", "--artifacts", cache)
        artifact.write_bytes(bad.read_bytes())
        assert "baseline two words" in cli("run", "iced", "--", "two words")
        assert status("iced")["active"] == 1
        manifest.write_bytes(old)
        cli("stage", "iced")
        assert status("iced")["pending"] is None
        assert status("iced")["highest"] == 3
        manifest.write_bytes(signed)
        for version, body in ((4, "exit 0"), (5, ': > "$CHAT_UPDATE_READY"; exit 1'), (6, "exec sleep 40")):
            publish("iced", version, script("bad", body))
            cli("stage", "iced")
            assert "baseline" in cli("run", "iced")
            assert status("iced")["active"] == 1

        good = script("good", 'if [ -n "$CHAT_UPDATE_READY" ]; then : > "$CHAT_UPDATE_READY"; fi\necho good')
        publish("iced", 7, good)
        cli("stage", "iced")
        assert "good" in cli("run", "iced")
        assert status("iced")["active"] == 7
        assert status("qt")["highest"] == 2
    cli("check", "iced", fail=True)
    assert "good" in cli("run", "iced")
    cached = root / ".updates/chat-desktop/v7/chat-desktop"
    cached.write_bytes(b"x" * cached.stat().st_size)
    assert "baseline" in cli("run", "iced")
    assert status("iced")["active"] == 1
    print("签名、文件校验、版本限制、异常退出、离线启动和本地损坏回退通过")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="在隔离网络与 Xvfb 中验证 Linux 桌面端签名更新、离线启动与回退")
    parser.add_argument("--updater", type=Path, default="target/release/chat-update")
    parser.add_argument("--server", type=Path, default="target/release/chat-server")
    parser.add_argument("--qt", type=Path, default="build/qt/client")
    parser.add_argument("--iced", type=Path, default="target/release/chat-desktop")
    args = parser.parse_args()
    if not __debug__:
        parser.error("验收需要启用 Python 断言")
    if {name for _, name in socket.if_nameindex()} != {"lo"}:
        os.execvp("unshare", ["unshare", "--user", "--map-current-user", "--net", "--keep-caps",
                              "sh", "-ec", 'ip link set lo up && exec "$@"', "sh", sys.executable,
                              "-B", __file__, *sys.argv[1:]])
    with tempfile.TemporaryDirectory() as root:
        sys.exit(run_x11(Path(root), "import desktop_updates; desktop_updates.exercise(*sys.argv[1:])",
                        root, args.updater.resolve(), args.server.resolve(), args.qt.resolve(), args.iced.resolve()))
