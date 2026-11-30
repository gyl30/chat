"""Exercise the planned profile workload using two actual Qt clients and SQLite."""

import asyncio
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import time

from avatars import png_size
from desktop import Desktop
from fixture import fixture
from soak_profile import observe_peer, profile_avatar, profile_intent


async def run(probe):
    async with fixture() as (db, _login, a, _b, _direct, _pid):
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        with tempfile.TemporaryDirectory(prefix="chat-soak-profile-") as directory:
            root = Path(directory)
            writer, peer = Desktop(), Desktop()

            def record(event, **fields):
                print(json.dumps(dict(event=event, **fields), ensure_ascii=False), flush=True)

            try:
                await writer.start(probe, root / "writer", url, "a", 1, "pass", platform="offscreen")
                await peer.start(probe, root / "peer", url, "b", 2, "pass", platform="offscreen")
                await peer.call("contacts", open=True)
                await peer.wait("contacts", lambda r: "a" in r["names"])
                await peer.call("contacts", profile=True)
                await peer.wait("contacts", lambda r: r.get("profile") == "a")
                intent = profile_intent("局部复验", 1, (16, 132, 211))
                deadline = time.monotonic() + 20
                write, read = await asyncio.gather(profile_avatar(writer, intent, root / "avatar.png", record, deadline),
                                                  observe_peer(peer, intent, record, deadline))
                assert write and read
                with closing(sqlite3.connect(db)) as conn:
                    nickname, signature, revision, media_type, data = conn.execute("""
                        SELECT u.nickname,u.signature,u.avatar_revision,a.media_type,a.data
                        FROM users u JOIN user_avatars a ON a.user_id=u.id WHERE u.id=?
                        """, (intent["user"],)).fetchone()
                    assert (nickname, signature, revision, media_type) == (intent["nickname"], intent["signature"], 1, "image/png")
                    assert png_size(data) == (256, 256)
                assert not (await writer.call("desktop_environment")).get("modalId")
                print("PASS Qt live profile/avatar: independent intent, SQLite revision/normalized image, natural peer card")
            finally:
                await writer.stop()
                await peer.stop()


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1]))
