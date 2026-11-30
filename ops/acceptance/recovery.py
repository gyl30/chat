"""Quiescent, paired Chat/Silo backup, cold restore and business-level verification."""

import argparse
import asyncio
from contextlib import AsyncExitStack
from datetime import datetime, timezone
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import stat
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request

from websockets.asyncio.server import serve
from desktop import Desktop, Gate, until
from isolated import Store, begin, chat, login, put
from retire_group_files import migrate


def admin(*args, env=None):
    subprocess.run(
        [sys.executable, str(Path(__file__).resolve().parents[1] / "chat_admin.py"), *map(str, args)],
        check=True,
        env=env,
    )


def volume_digest(root):
    manifest = sha256()
    for path in sorted(root.rglob("*")):
        if path.is_file():
            checksum = sha256()
            with path.open("rb") as source:
                for block in iter(lambda: source.read(1024 * 1024), b""):
                    checksum.update(block)
            manifest.update(json.dumps([str(path.relative_to(root)), checksum.hexdigest()]).encode() + b"\n")
    return manifest.hexdigest()


async def drill(root, gate, entry, probe, *, source_probe=None, source_server=None):
    ui = Desktop()
    store = Store()
    db = root / "source.sqlite"
    payload = b"shared object"
    # Cross a real part boundary. The server determines its length.
    large = b"R" * (17 * 1024 * 1024)
    with store.node(root / "source-silo") as (s3, env):
        s3.create_bucket(Bucket=store.bucket)
        with chat(db, env, server=source_server) as url:
            async with AsyncExitStack() as stack:
                a = await login(stack, url, "a", "a", True)
                b = await login(stack, url, "b", "b", True)
                c = await login(stack, url, "c", "c", True)
                for user, client in [(2, b), (3, c)]:
                    await a.ok("send_friend_request", user=user)
                    await client.ok("respond_friend_request", user=1, accept=True)
                g = (await a.ok("create_group", title="恢复验证", members=[2]))["conversation"]
                ids = []
                for n in range(3):
                    ids.append(
                        (await a.ok("send_message", conversation=g, text=f"恢复月份{n}", client_id=30 + n))["id"]
                    )
                    if n == 0:
                        await a.ok("invite_group_members", conversation=g, members=[3])
                await b.ok("clear_history", conversation=g, through=ids[1])
                with sqlite3.connect(db) as conn:
                    conn.executemany(
                        "update messages set created_at=? where id=?", zip([1736942400000, 1739404800000], ids)
                    )
                for month in ("2025-01", "2025-02"):
                    admin("--db", db, "archive", month)
                part = await begin(a, g, 100, payload)
                await a.ok("confirm_attachment", upload=100, number=1, etag=put(part["url"], payload))
                f = await a.ok("finish_attachment", upload=100)
                key = f["attachment"]["object_key"]
                forwarded = await a.ok("send_message", conversation=g, client_id=101, forward=f["id"])
                gate.upstream = url
                gate.hold.add("confirm_attachment")
                await ui.start(source_probe or probe, root, entry)
                stack.push_async_callback(ui.stop)
                await ui.wait("select", lambda r: r["ok"], conv=g)
                source_path = root / "原设备续传.bin"
                source_path.write_bytes(large)
                await ui.call("upload", conv=g, path=str(source_path))
                await gate.caught("confirm_attachment")
                row = (await ui.call("transfers"))["labels"][0]
                assert source_path.name in row
                assert (await ui.call("transfers", label=row, action="暂停上传"))["triggered"]

                def paused():
                    with sqlite3.connect(db) as c:
                        return c.execute(
                            "select client_id,part_size,object_key,multipart from attachment_uploads where state='paused'"
                        ).fetchone()

                client_id, length, object_key, upload = await until(paused, "original Qt task paused")
                assert 0 < length < len(large)
                (journal,) = (root / "data").rglob("tasks.sqlite3")
                with sqlite3.connect(journal) as conn:
                    assert conn.execute("select path from tasks where client=?", (client_id,)).fetchone() == (
                        str(source_path),
                    )
                await ui.stop()
                gate.held.clear()
                gate.hold.clear()
                with sqlite3.connect(db) as conn:
                    conn.execute(
                        "update attachment_uploads set touched=touched-14*86400000 where client_id=?", (client_id,)
                    )

                def parts(client):
                    return [
                        (p["PartNumber"], p["Size"])
                        for p in client.list_parts(Bucket=store.bucket, Key=object_key, UploadId=upload)["Parts"]
                    ]

                assert parts(s3) == [(1, length)]
    point = datetime.now(timezone.utc).isoformat()
    admin("--db", db, "backup", root / "bundle")
    assert stat.S_IMODE((root / "bundle").stat().st_mode) == 0o700
    shutil.copytree(root / "source-silo", root / "silo-backup")
    volume_sha256 = volume_digest(root / "silo-backup")
    assert volume_sha256 == volume_digest(root / "source-silo")
    start = time.monotonic()
    admin("verify-backup", root / "bundle")
    admin("restore", root / "bundle", root / "restored")
    assert stat.S_IMODE((root / "restored").stat().st_mode) == 0o700
    db = root / "restored/chat.sqlite3"
    admin("--db", db, "check")
    admin("--db", db, "archive-check")
    if source_server:
        for candidate, table, component in (
            (db, "conversation_files", "server"),
            (journal, "group_file_tasks", "client"),
        ):
            with sqlite3.connect(candidate) as conn:
                legacy = conn.execute("SELECT 1 FROM sqlite_schema WHERE name=?", (table,)).fetchone()
            if legacy:
                migrate(candidate, component)
    shutil.copytree(root / "silo-backup", root / "restored-silo")
    assert volume_sha256 == volume_digest(root / "restored-silo")
    with store.node(root / "restored-silo") as (s3, env):
        assert parts(s3) == [(1, length)]
        with chat(db, env) as url:
            async with AsyncExitStack() as stack:
                a, b, c = [await login(stack, url, k, k) for k in "abc"]
                print(
                    f"UTC recovery point={point} RTO to authenticated service={time.monotonic() - start:.3f}s",
                    flush=True,
                )
                for rpc, visible in [(a, ids), (b, ids[2:]), (c, ids[1:])]:
                    result = await rpc.ok("search_all_messages", query="恢复月份")
                    assert [m["id"] for m in result["messages"]] == visible[::-1]
                    for anchor in ids:
                        response = await rpc.ask("get_messages", conversation=g, around=anchor)
                        assert ("result" in response) == (anchor in visible)
                await a.ok("remove_group_member", conversation=g, user=3)
                assert not (await c.ok("search_all_messages", query="恢复月份"))["messages"]
                assert "error" in await c.ask("get_messages", conversation=g, around=ids[-1])
                await a.ok("invite_group_members", conversation=g, members=[3])
                assert not (await c.ok("search_all_messages", query="恢复月份"))["messages"]
                foreign = await login(stack, url, "a", "d")
                assert "error" in await foreign.ask("resume_attachment", upload=client_id)
                gate.upstream = url
                gate.hold.add("confirm_attachment")
                gate.messages.clear()
                await ui.start(probe, root, entry)
                stack.push_async_callback(ui.stop)
                row = (await ui.wait("transfers", lambda r: any(source_path.name in v for v in r["labels"])))[
                    "labels"
                ][0]
                assert (await ui.call("transfers", label=row, action="继续上传"))["triggered"]
                await gate.caught("confirm_attachment")
                confirms = [v["params"] for v in gate.messages if v["method"] == "confirm_attachment"]
                assert [(p["upload"], p["number"]) for p in confirms] == [(client_id, 2)]
                with sqlite3.connect(db) as conn:
                    touched = conn.execute(
                        "select touched from attachment_uploads where client_id=?", (client_id,)
                    ).fetchone()[0]
                    assert abs(time.time() * 1000 - touched) < 60000
                await gate.release("confirm_attachment")

                def published():
                    with sqlite3.connect(db) as conn:
                        return conn.execute(
                            "select m.id from messages m join message_attachments ma on ma.message_id=m.id where client_id=? and object_key=?",
                            (client_id, object_key),
                        ).fetchone()

                (mid,) = await until(published, "original Qt task published")

                def retired():
                    with sqlite3.connect(journal) as c:
                        return not c.execute("select 1 from tasks where client=?", (client_id,)).fetchone()

                await until(retired, "original SDK journal retired")
                await ui.stop()

                def download(auth):
                    with urllib.request.urlopen(auth["url"]) as response:
                        return response.read()

                assert download(await a.ok("get_attachment", conversation=g, message=mid)) == large
                assert download(await a.ok("get_attachment", conversation=g, message=f["id"])) == payload
                await a.ok("delete_message", conversation=g, message=f["id"])
                assert download(await b.ok("get_attachment", conversation=g, message=forwarded["id"])) == payload
                denied = await c.ask("get_attachment", conversation=g, message=forwarded["id"])
                assert denied.get("error", {}).get("code") == -32007
                new_copy = await b.ok("send_message", conversation=g, client_id=102, forward=forwarded["id"])
                assert download(await c.ok("get_attachment", conversation=g, message=new_copy["id"])) == payload
                await b.ok("delete_message", conversation=g, message=new_copy["id"])
                await a.ok("delete_message", conversation=g, message=forwarded["id"])
        with chat(db, env):
            keys = {o["Key"] for o in s3.list_objects_v2(Bucket=store.bucket).get("Contents", [])}
            assert key not in keys and object_key in keys
            mcenv = dict(os.environ, MC_CONFIG_DIR=str(root / "mc"),
                         MC_HOST_drill=f"http://chat-accept:{store.secret}@{env['CHAT_S3_ENDPOINT']}")
            admin("--db", db, "objects", "drill/" + store.bucket, "--checksum", env=mcenv)
        print(json.dumps(dict(recovery_point=point, bucket=store.bucket, volume_sha256=volume_sha256,
                              database_sha256=(root / "bundle/database.sha256").read_text().strip(),
                              upload_client_id=client_id, multipart_id=upload, object_key=object_key,
                              first_part_bytes=length, confirmed_after_restore=2,
                              download_sha256=sha256(large).hexdigest())))
        print(
            f"PASS original device resume, cross-month permissions, shared references and GC; verified in {time.monotonic() - start:.3f}s"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe")
    parser.add_argument("--source-server")
    parser.add_argument("--source-probe")
    args = parser.parse_args()
    if bool(args.source_server) != bool(args.source_probe):
        parser.error("--source-server and --source-probe must be supplied together")
    with tempfile.TemporaryDirectory() as directory:

        async def run():
            gate = Gate(None)
            async with serve(gate.handle, "127.0.0.1", 0) as proxy:
                entry = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
                await drill(
                    Path(directory), gate, entry, args.probe,
                    source_probe=args.source_probe, source_server=args.source_server,
                )

        asyncio.run(run())
