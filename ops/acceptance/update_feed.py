from contextlib import closing
import hashlib
import http.client
import os
import subprocess
from pathlib import Path
import tempfile
import time

from isolated import port, process


def check_feed(server, storage):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        feed = root / "feed"
        feed.mkdir()
        listen = port()
        origin = f"http://127.0.0.1:{listen}"
        command = [server, "--bind", "127.0.0.1", str(listen), "4", root / "test.sqlite"]
        env = dict(os.environ, **storage)
        env.pop("CHAT_UPDATE_DIR", None)

        def request(name, method="GET", status=200):
            connection = http.client.HTTPConnection("127.0.0.1", listen, timeout=5)
            try:
                connection.request(method, "/api/v1/updates/" + name)
                response = connection.getresponse()
                assert response.status == status, (name, response.status, status)
                return response.headers, response.read()
            finally:
                connection.close()

        manifest = "qt-linux-x86_64.json"
        data = b"x" * 65536
        (feed / manifest).write_bytes(data)
        with process(command, env, origin + "/health"):
            request(manifest, status=404)

        for invalid in ("relative", str(root / "missing"), str(feed / manifest)):
            result = subprocess.run(command, env=dict(env, CHAT_UPDATE_DIR=invalid), capture_output=True, timeout=10)
            assert result.returncode > 0 and b"CHAT_UPDATE_DIR" in result.stderr + result.stdout
        env["CHAT_UPDATE_DIR"] = str(feed)
        with process(command, env, origin + "/health"):
            headers, body = request(manifest, "HEAD")
            assert int(headers["Content-Length"]) == len(data) and not body
            request(manifest, "POST", 405)
            headers, body = request(manifest)
            assert headers["Content-Type"] == "application/json" and body == data
            assert headers["Cache-Control"] == "no-store"
            for name in ("iced-linux-x86_64.json", "qt-linux-aarch64.json", "iced-linux-aarch64.json",
                         "qt-windows-x86_64.json", "iced-windows-x86_64.json"):
                (feed / name).write_bytes(data)
                assert request(name)[1] == data

            binary = bytes(range(256)) * 720 + b"last"
            name = hashlib.sha256(binary).hexdigest() + ".bin"
            package = feed / name
            package.write_bytes(binary)
            headers, body = request(name)
            assert headers["Content-Type"] == "application/octet-stream"
            assert int(headers["Content-Length"]) == len(binary) and body == binary
            for other in ("other.json", "short.bin", "A" * 64 + ".bin"):
                (feed / other).write_bytes(data)
                request(other, status=404)
            if os.name == "posix":
                (feed / manifest).unlink()
                (feed / manifest).symlink_to("other.json")
                request(manifest, status=404)
                (feed / manifest).unlink()
            (feed / manifest).write_bytes(data + b"x")
            request(manifest, status=404)
            (feed / manifest).write_bytes(b"next")
            with package.open("wb") as file:
                file.truncate(128 * 1024 * 1024 + 1)
            request(name, status=404)
            with package.open("r+b") as file:
                file.truncate(128 * 1024 * 1024)
            with closing(http.client.HTTPConnection("127.0.0.1", listen, timeout=5)) as slow:
                slow.request("GET", "/api/v1/updates/" + name)
                with slow.getresponse() as response:
                    assert response.status == 200 and response.read(1) == b"\x00"
                    assert request(manifest, status=503)[0]["Retry-After"] == "1"
            deadline = time.monotonic() + 5
            while True:
                try:
                    assert request(manifest)[1] == b"next"
                    break
                except AssertionError:
                    if time.monotonic() > deadline:
                        raise
                    time.sleep(0.05)
    print(f"PASS {server} 更新目录开关、只读清单、分块下载、文件限制、取消后释放并发名额")
