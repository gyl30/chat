import asyncio
from pathlib import Path
import sys
import tempfile
import time

from websockets.asyncio.client import connect
from websockets.exceptions import InvalidStatus

from desktop import Desktop
from fixture import fixture

LIMIT = 16
BUDGET = 2.0
BURST = 20


async def rejected(url):
    started = time.monotonic()
    try:
        async with connect(url, open_timeout=10):
            raise AssertionError("connection over the limit was admitted")
    except InvalidStatus as error:
        response = error.response
        assert response.status_code == 503, response.status_code
        assert response.headers.get("Retry-After") == "1", response.headers
        return time.monotonic() - started


async def desktop_reports_busy(probe, url):
    with tempfile.TemporaryDirectory(prefix="chat-busy-") as directory:
        ui = Desktop()
        await ui.launch(probe, Path(directory), url)
        try:
            await ui.call("login", user="a")
            status = await ui.wait("login_status", lambda r: r["text"])
            assert status["text"] == "服务器繁忙，请稍后重试", status
        finally:
            await ui.stop()


async def main(probe):
    async with fixture() as (db, login, a, b, direct, pid):
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        held = []
        try:
            while True:
                try:
                    held.append(await connect(url, open_timeout=BUDGET))
                except InvalidStatus as error:
                    assert error.response.status_code == 503, error.response.status_code
                    break
                assert len(held) <= LIMIT, "server admitted more connections than its limit"
            assert len(held) + 2 == LIMIT, len(held)
            elapsed = await rejected(url)
            assert elapsed < BUDGET, elapsed
            burst = await asyncio.gather(*(rejected(url) for _ in range(BURST)))
            assert max(burst) < BUDGET * 2, burst
            if probe:
                await desktop_reports_busy(probe, url)
            await held.pop().close()
            readmitted = None
            for _ in range(40):
                try:
                    readmitted = await connect(url, open_timeout=BUDGET)
                    break
                except InvalidStatus:
                    await asyncio.sleep(0.05)
            assert readmitted is not None, "freed slot was not reused"
            held.append(readmitted)
            await a.ok("get_contacts")
        finally:
            for ws in held:
                await ws.close()
        print(
            f"PASS connection limit answers 503 with Retry-After in {elapsed:.3f}s, "
            f"{BURST} concurrent rejections in {max(burst):.3f}s, and reuses a freed slot",
            flush=True,
        )


asyncio.run(main(sys.argv[1] if len(sys.argv) > 1 else None))
