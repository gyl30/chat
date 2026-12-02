"""Loopback-only operational regressions for archive and object recovery."""

import argparse
import asyncio
from contextlib import AsyncExitStack, asynccontextmanager, closing, contextmanager
from datetime import datetime, timezone
from hashlib import sha256
import os
from pathlib import Path
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
from urllib.request import urlopen

from websockets.asyncio.server import serve
from desktop import Desktop, Gate, until
from isolated import Store, begin, chat, login, port, process, put
from retire_group_files import migrate
from s3_transport import direct


ADMIN = Path(__file__).resolve().parents[1] / "chat_admin.py"
SERVER = os.environ.get("CHAT_TEST_SERVER", "build/server")


def admin(*args, **options):
    return subprocess.run([sys.executable, ADMIN, *map(str, args)], text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=20, **options)


def success(result):
    assert result.returncode == 0, result.stdout
    return result.stdout


def failure(result, phrase):
    assert result.returncode != 0 and phrase in result.stdout, result.stdout


async def send_attachment(sender, conv, ident, payload, *, finish=True):
    grant = await begin(sender, conv, ident, payload)
    tag = await asyncio.to_thread(put, grant["url"], payload)
    await sender.ok("confirm_attachment", upload=ident, number=grant["number"], etag=tag)
    if finish:
        return await sender.ok("finish_attachment", upload=ident)
    return grant


def reject_start(db, config, *, listen=None, diagnostic=b"Silo"):
    listen = listen or port()
    with tempfile.TemporaryFile() as log, subprocess.Popen([SERVER, str(listen), "8", db],
                                                            env=dict(os.environ, **config), stdout=log,
                                                            stderr=subprocess.STDOUT) as proc:
        try:
            try:
                code = proc.wait(4)
            except subprocess.TimeoutExpired:
                with urlopen(f"http://127.0.0.1:{listen}/health", timeout=1) as response:
                    status = response.status
                raise AssertionError(f"unmatched object storage was advertised healthy ({status})")
            log.seek(0)
            assert code != 0 and diagnostic in log.read(), code
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(15)


@asynccontextmanager
async def connected(db, env, *, server=None):
    with chat(db, env, server=server) as url:
        async with AsyncExitStack() as stack:
            yield url, stack


async def startup(root):
    store = Store()
    db = root / "published.sqlite"
    paused = root / "paused.sqlite"
    with store.node(root / "silo") as (api, env):
        async with connected(db, env) as (url, stack):
            sender, conv = await direct(stack, url)
            sent = await send_attachment(sender, conv, 901, b"published")
        async with connected(paused, env) as (url, stack):
            sender, conv = await direct(stack, url)
            await begin(sender, conv, 902, b"paused")
            await sender.ok("pause_attachment", upload=902)
        for database, wrong_bucket in ((db, "absent-published"), (paused, "absent-paused")):
            reject_start(database, dict(env, CHAT_S3_BUCKET=wrong_bucket))
        assert {row["Name"] for row in api.list_buckets()["Buckets"]} == {store.bucket}
        api.create_bucket(Bucket="unrelated-empty")
        reject_start(db, dict(env, CHAT_S3_BUCKET="unrelated-empty"))
        reject_start(db, dict(env, CHAT_S3_ENDPOINT=f"127.0.0.1:{port()}"))
        reject_start(root / "missing-parent" / "chat.sqlite", env, diagnostic=b"cannot open")
        reject_start(db, dict(env, CHAT_S3_HTTPS="invalid"), diagnostic=b"CHAT_S3_HTTPS")
        reject_start(db, dict(env, CHAT_S3_PRESIGN_ENDPOINT="http://127.0.0.1/"), diagnostic=b"CHAT_S3_PRESIGN_ENDPOINT")
        async with connected(db, env) as (url, stack):
            sender = await login(stack, url, "a", "a")
            item = await sender.ok("get_attachment", conversation=sent["conversation"], message=sent["id"])
            with urlopen(item["url"], timeout=2) as response:
                assert sha256(response.read()).hexdigest() == sha256(b"published").hexdigest()
        with chat(root / "fresh.sqlite", dict(env, CHAT_S3_BUCKET="fresh")):
            assert "fresh" in {row["Name"] for row in api.list_buckets()["Buckets"]}
        with socket.socket() as occupied:
            occupied.bind(("0.0.0.0", 0))
            occupied.listen()
            reject_start(root / "occupied.sqlite", dict(env, CHAT_S3_BUCKET="must-not-create"),
                         listen=occupied.getsockname()[1], diagnostic=b"bind failed")
        assert "must-not-create" not in {row["Name"] for row in api.list_buckets()["Buckets"]}
    print("PASS wrong store, invalid settings and busy port refused; valid store opens and a new bucket can be created")


async def objects(root):
    store = Store()
    db = root / "chat.sqlite"
    with store.node(root / "silo") as (api, env):
        async with connected(db, env) as (url, stack):
            sender, conv = await direct(stack, url)
            sent = await send_attachment(sender, conv, 101, b"attached")
            await begin(sender, conv, 102, b"finished but not published")
            await sender.ok("pause_attachment", upload=102)
        with sqlite3.connect(db) as sqlite:
            key, expected = sqlite.execute("SELECT object_key,size FROM attachment_uploads WHERE client_id=102").fetchone()
        stored = sent["attachment"]["object_key"]
        alias = "http://chat-accept:" + store.secret + "@" + env["CHAT_S3_ENDPOINT"]
        mc_env = dict(os.environ, MC_HOST_operational=alias, MC_CONFIG_DIR=str(root / "mc"))

        def audit():
            return admin("--db", db, "objects", "operational/" + store.bucket, "--checksum", env=mc_env)

        success(audit())
        api.put_object(Bucket=store.bucket, Key=key, Body=b"wrong")
        failure(audit(), f"size mismatch {key}")
        api.put_object(Bucket=store.bucket, Key=key, Body=b"x" * expected)
        failure(audit(), f"checksum mismatch {key}")
        api.put_object(Bucket=store.bucket, Key=key, Body=b"finished but not published")
        success(audit())
        api.delete_object(Bucket=store.bucket, Key=stored)
        orphan = "attachments/disposable"
        api.put_object(Bucket=store.bucket, Key=orphan, Body=b"candidate")
        result = audit()
        failure(result, f"missing {stored}")
        assert f"orphan candidate {orphan}" in result.stdout
        assert api.head_object(Bucket=store.bucket, Key=orphan)["ContentLength"] == 9
    print("PASS read-only audit found mismatched completed uploads, missing objects and orphan candidates")


async def archives(root):
    db = root / "live.sqlite"
    store = Store()
    with store.node(root / "silo") as (_, env):
        async with connected(db, env) as (url, stack):
            sender, conv = await direct(stack, url)
            sent = [(await sender.ok("send_message", conversation=conv, client_id=300+n, text=body))["id"]
                    for n, body in enumerate(("跨月前🎈", "旧正文", "下一月", "等待撤回"))]
            resolve = lambda date: int(datetime.fromisoformat(date).replace(tzinfo=timezone.utc).timestamp()*1000)
            with sqlite3.connect(db) as sqlite:
                sqlite.executemany("UPDATE messages SET created_at=? WHERE id=?", zip(map(resolve, (
                    "2025-01-31T23:59:59.999", "2025-02-01T00:00:00", "2025-03-01T00:00:00", "2025-02-28T23:59:59.999")), sent))
            success(admin("--db", db, "archive", "2025-01"))
            failure(admin("--db", db, "archive", datetime.now(timezone.utc).strftime("%Y-%m")), "completed UTC month")

            hook = """
import os, runpy, signal, sys
link = os.link
def pause(src, dst):
    link(src, dst)
    print('cold file published', flush=True)
    os.kill(os.getpid(), signal.SIGSTOP)
os.link = pause
sys.argv = sys.argv[1:]
runpy.run_path(sys.argv[0], run_name='__main__')
"""
            backup = root / "online"
            with subprocess.Popen([sys.executable, "-c", hook, ADMIN, "--db", db, "archive", "2025-02"],
                                  stdout=subprocess.PIPE, text=True) as archiver:
                try:
                    assert await asyncio.wait_for(asyncio.to_thread(archiver.stdout.readline), 10) == "cold file published\n"
                    pending = asyncio.create_task(asyncio.to_thread(admin, "--db", db, "backup", backup))
                    await sender.ok("edit_message", conversation=conv, message=sent[1], text="新正文")
                    await sender.ok("delete_message", conversation=conv, message=sent[3])
                    await sender.ok("send_message", conversation=conv, client_id=399, text="WAL 中已提交")
                    assert not pending.done() and not backup.exists()
                finally:
                    archiver.kill()
                    assert archiver.wait(10) == -signal.SIGKILL
                success(await pending)
            success(admin("verify-backup", backup))
            success(admin("--db", db, "archive", "2025-02"))
            assert "already complete" in success(admin("--db", db, "archive", "2025-02"))
            with sqlite3.connect(db) as sqlite:
                rows = sqlite.execute("SELECT body,archive_key,deleted FROM messages ORDER BY id").fetchall()
                assert rows[0][0] is None and rows[0][1]
                assert rows[1] == ("新正文", None, 0) and rows[2] == ("下一月", None, 0) and rows[3][2]
            final = root / "final"
            await interrupt_publish("--db", db, "backup", final)
            assert not final.exists(), "backup published an empty destination before the rename"
            await competing_publish(final, "--db", db, "backup")
            success(admin("verify-backup", final))
            with sqlite3.connect(backup / "chat.sqlite3") as snapshot:
                assert snapshot.execute("SELECT body FROM messages WHERE client_id=399").fetchone() == ("WAL 中已提交",)

        restored = root / "restored"
        await interrupt_publish("restore", final, restored)
        assert not restored.exists(), "restore published an empty destination before the rename"
        await competing_publish(restored, "restore", final)
        restored_db = restored / "chat.sqlite3"
        failure(admin("restore", final, restored), "File exists")
        cold = next((restored / "chat.sqlite3.archives").glob(rows[0][1] + ".sqlite3"))
        held = root / "immutable.sqlite3"
        cold.rename(held)
        failure(admin("--db", restored_db, "check"), "No such file")
        async with connected(restored_db, env) as (url, stack):
            sender = await login(stack, url, "a", "a")
            assert "error" in await sender.ask("get_messages", conversation=conv)
            assert "error" in await sender.ask("search_all_messages", query="跨月前")
            shutil.copyfile(held, cold)
            history = await sender.ok("get_messages", conversation=conv)
            assert {"跨月前🎈", "新正文", "下一月", "WAL 中已提交"} <= {m["text"] for m in history["messages"]}
        success(admin("--db", restored_db, "check"))
        with sqlite3.connect(restored_db) as sqlite:
            sqlite.execute("UPDATE archives SET state='failed',sha256=NULL WHERE object_key=?", (rows[0][1],))
        failure(admin("--db", restored_db, "check"), "missing archive checksum")
        failure(admin("--db", restored_db, "backup", root / "unverifiable"), "missing archive checksum")
        assert not (root / "unverifiable").exists()
        saved_cold = final / "chat.sqlite3.archives" / cold.name
        with saved_cold.open("r+b") as file:
            file.write(b"corrupt")
        failure(admin("verify-backup", final), "archive SHA-256 mismatch")
        checksum = final / "database.sha256"
        checksum.write_text("0" * 64 + "\n")
        failure(admin("verify-backup", final), "SHA-256 mismatch")
        missing = root / "should-not-publish"
        failure(admin("restore", final, missing), "SHA-256 mismatch")
        assert not missing.exists()
    print("PASS online WAL backup, atomic backup/restore publication, interrupted archiving, UTC boundaries, concurrent edit/recall, missing or corrupt archives")


PUBLISH_HOOK = """
import os, runpy, signal, sys
phase = sys.argv[1]
sys.argv = sys.argv[2:]
def pause(frame, event, _arg):
    if (event == phase and ((frame.f_code.co_name == 'publish_directory' and frame.f_code.co_filename == sys.argv[0])
                            or (frame.f_code.co_name == 'rename' and frame.f_back.f_code.co_name == 'new_directory'))):
        print('publication boundary', flush=True)
        os.kill(os.getpid(), signal.SIGSTOP)
    return pause
sys.settrace(pause)
runpy.run_path(sys.argv[0], run_name='__main__')
"""

@asynccontextmanager
async def paused_publication(phase, *args):
    with subprocess.Popen([sys.executable, "-c", PUBLISH_HOOK, phase, ADMIN, *map(str, args)],
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as proc:
        try:
            def reached_boundary():
                for line in proc.stdout:
                    if line == "publication boundary\n":
                        os.waitid(os.P_PID, proc.pid, os.WSTOPPED)
                        return True
                return False

            assert await asyncio.wait_for(asyncio.to_thread(reached_boundary), 10), "publication boundary not reached"
            yield proc
        finally:
            if proc.poll() is None:
                proc.kill()
                assert proc.wait(10) == -signal.SIGKILL


async def interrupt_publish(*args):
    async with paused_publication("call", *args) as proc:
        proc.kill()
        assert proc.wait(10) == -signal.SIGKILL


async def competing_publish(target, *args):
    target.mkdir()
    original_inode = target.stat().st_ino
    failure(admin(*args, target), "File exists")
    assert target.stat().st_ino == original_inode and not list(target.iterdir())
    target.rmdir()
    async with (paused_publication("call", *args, target) as first,
                paused_publication("call", *args, target) as second):
        assert not target.exists(), target
        for proc in (first, second):
            proc.send_signal(signal.SIGCONT)
        results = [(proc.wait(10), proc.stdout.read()) for proc in (first, second)]
    assert sorted(status for status, _ in results) == [0, 1], results
    assert all("File exists" in output for status, output in results if status), results
    published = (target / "chat.sqlite3").read_bytes()
    failure(admin(*args, target), "File exists")
    assert (target / "chat.sqlite3").read_bytes() == published

    after = target.with_name(target.name + "-after-publish")
    async with paused_publication("return", *args, after) as proc:
        after_bytes = (after / "chat.sqlite3").read_bytes()
        assert after_bytes
        proc.kill()
        assert proc.wait(10) == -signal.SIGKILL
    failure(admin(*args, after), "File exists")
    assert (after / "chat.sqlite3").read_bytes() == after_bytes
    if args[0] == "restore":
        success(admin("--db", after / "chat.sqlite3", "check"))
    else:
        success(admin("verify-backup", after))


@contextmanager
def bounded_volume(root):
    mount = root / "limited"
    mount.mkdir()
    subprocess.run(["mount", "-t", "tmpfs", "-o", "size=16m", "tmpfs", mount], check=True)
    try:
        yield mount
    finally:
        subprocess.run(["umount", mount], check=True)


async def disk_full(root):
    with bounded_volume(root) as limited, Store().node(root / "silo") as (_, env):
        db = limited / "chat.sqlite3"
        async with connected(db, env) as (url, stack):
            sender, conv = await direct(stack, url)
            original = (await sender.ok("send_message", conversation=conv, client_id=1, text="committed"))["id"]
            success(admin("--db", db, "backup", root / "before"))
            with closing(sqlite3.connect(db)) as sqlite:
                sqlite.execute("PRAGMA wal_checkpoint(TRUNCATE)").fetchone()
            filler = limited / "filler"
            with filler.open("wb") as file:
                info = os.statvfs(limited)
                os.posix_fallocate(file.fileno(), 0, info.f_bavail * info.f_frsize)
            assert os.statvfs(limited).f_bavail == 0
            assert "error" in await sender.ask("send_message", conversation=conv, client_id=2, text="x" * 20000)
            assert "error" in await sender.ask("edit_message", conversation=conv, message=original, text="x" * 20000)
            assert "error" in await sender.ask("delete_message", conversation=conv, message=original)
            failure(admin("--db", db, "backup", limited / "full-backup"), "full")
            failure(admin("restore", root / "before", limited / "full-restore"), "No space")
            assert not (limited / "full-backup").exists() and not (limited / "full-restore").exists()
            archival = root / "archive-source.sqlite3"
            shutil.copyfile(root / "before/chat.sqlite3", archival)
            archival.with_name(archival.name + ".archives").symlink_to(limited, target_is_directory=True)
            with sqlite3.connect(archival) as sqlite:
                sqlite.execute("UPDATE messages SET created_at=1736942400000")
            failure(admin("--db", archival, "archive", "2025-01"), "full")
            with closing(sqlite3.connect(db)) as sqlite:
                assert sqlite.execute("SELECT body,deleted FROM messages").fetchall() == [("committed", 0)]
            filler.unlink()
            success(admin("--db", archival, "archive", "2025-01"))
            success(admin("--db", archival, "archive-check"))
            await sender.ok("send_message", conversation=conv, client_id=2, text="x" * 20000)
            success(admin("--db", db, "backup", limited / "full-backup"))
            success(admin("restore", root / "before", limited / "full-restore"))
            success(admin("--db", db, "check"))
    print("PASS real ENOSPC rolls back send, edit and recall, rejects archive/backup/restore, then recovers")


async def readonly_silo(root):
    volume = root / "silo"
    volume.mkdir()
    subprocess.run(["mount", "--bind", volume, volume], check=True)
    try:
        store = Store()
        db = root / "io.sqlite"
        with store.node(volume) as (api, env):
            async with connected(db, env) as (url, stack):
                sender, conv = await direct(stack, url)
                payload = b"retained across Silo write errors"
                await send_attachment(sender, conv, 11, payload, finish=False)
                subprocess.run(["mount", "-o", "remount,bind,ro", volume], check=True)
                try:
                    assert os.statvfs(volume).f_flag & os.ST_RDONLY
                    assert "error" in await sender.ask("finish_attachment", upload=11)
                    with sqlite3.connect(db) as sqlite:
                        assert sqlite.execute("SELECT count(*) FROM messages").fetchone() == (0,)
                        key, upload = sqlite.execute("SELECT object_key,multipart FROM attachment_uploads").fetchone()
                    assert api.list_parts(Bucket=store.bucket, Key=key, UploadId=upload)["Parts"][0]["Size"] == len(payload)
                finally:
                    subprocess.run(["mount", "-o", "remount,bind,rw", volume], check=True)
                sent = await sender.ok("finish_attachment", upload=11)
                assert (await sender.ok("finish_attachment", upload=11))["id"] == sent["id"]
                assert api.get_object(Bucket=store.bucket, Key=key)["Body"].read() == payload
                success(admin("--db", db, "check"))
            try:
                async with connected(db, env) as (url, stack):
                    sender = await login(stack, url, "a", "a")
                    subprocess.run(["mount", "-o", "remount,bind,ro", volume], check=True)
                    await sender.ok("delete_message", conversation=conv, message=sent["id"])
                with closing(sqlite3.connect(db)) as sqlite:
                    assert sqlite.execute("SELECT reserved_at FROM attachment_cleanup WHERE object_key=?", (key,)).fetchone() == (0,)
                assert api.head_object(Bucket=store.bucket, Key=key)["ContentLength"] == len(payload)
            finally:
                subprocess.run(["mount", "-o", "remount,bind,rw", volume], check=True)
            with chat(db, env):
                assert not api.list_objects_v2(Bucket=store.bucket, Prefix=key).get("Contents")
                with closing(sqlite3.connect(db)) as sqlite:
                    assert not sqlite.execute("SELECT 1 FROM attachment_cleanup WHERE object_key=?", (key,)).fetchone()
    finally:
        subprocess.run(["umount", volume], check=True)
    print("PASS real Silo write failures retain multipart and cleanup work; retry publishes once and removes the last reference")


async def restart(root):
    db = root / "crash.sqlite"
    with Store().node(root / "silo") as (api, env):
        listen = port()
        url = f"ws://127.0.0.1:{listen}/ws"

        def serve():
            return process([SERVER, str(listen), "8", db], dict(os.environ, **env),
                           f"http://127.0.0.1:{listen}/health")

        payload = b"object committed before the attachment message"
        with serve() as proc:
            async with AsyncExitStack() as stack:
                sender, conv = await direct(stack, url)
                await sender.ok("send_message", conversation=conv, client_id=20, text="SQLite committed")
                await send_attachment(sender, conv, 21, payload, finish=False)
                with sqlite3.connect(db) as sqlite:
                    key, upload, bucket = sqlite.execute("SELECT object_key,multipart,? FROM attachment_uploads",
                                                        (env["CHAT_S3_BUCKET"],)).fetchone()
                parts = api.list_parts(Bucket=bucket, Key=key, UploadId=upload)["Parts"]
                api.complete_multipart_upload(Bucket=bucket, Key=key, UploadId=upload, MultipartUpload={
                    "Parts": [{"PartNumber": part["PartNumber"], "ETag": part["ETag"]} for part in parts]})
                with sqlite3.connect(db) as sqlite:
                    assert not sqlite.execute("SELECT 1 FROM messages WHERE client_id=21").fetchone()
                proc.kill()
                assert proc.wait(10) == -signal.SIGKILL
        with serve() as proc:
            async with AsyncExitStack() as stack:
                sender = await login(stack, url, "a", "a")
                assert (await sender.ok("resume_attachment", upload=21))["number"] == 0
                sent = await sender.ok("finish_attachment", upload=21)
                assert (await sender.ok("finish_attachment", upload=21))["id"] == sent["id"]
                auth = await sender.ok("get_attachment", conversation=conv, message=sent["id"])
                with urlopen(auth["url"], timeout=2) as response:
                    assert sha256(response.read()).digest() == sha256(payload).digest()
                proc.terminate()
                assert proc.wait(15) == 0
        success(admin("--db", db, "check"))
        with sqlite3.connect(db) as sqlite:
            assert sqlite.execute("SELECT client_id FROM messages ORDER BY id").fetchall() == [(20,), (21,)]
            assert not sqlite.execute("SELECT 1 FROM attachment_uploads").fetchone()
    print("PASS SIGKILL after object completion, original multipart recovered and published once, SIGTERM exited cleanly")


async def outbox(root, probe):
    db = root / "outbox.sqlite3"
    ui = Desktop()
    with Store().node(root / "silo") as (_, env):
        listen = port()
        upstream = f"ws://127.0.0.1:{listen}/ws"
        gate = Gate(upstream)

        def server():
            return process([SERVER, str(listen), "16", db], dict(os.environ, **env),
                           f"http://127.0.0.1:{listen}/health")

        def saved(ident):
            with closing(sqlite3.connect(db)) as sqlite:
                return sqlite.execute("SELECT id,body FROM messages WHERE client_id=?", (ident,)).fetchall()

        async with serve(gate.handle, "127.0.0.1", 0) as proxy:
            url = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
            try:
                with server() as proc:
                    async with AsyncExitStack() as stack:
                        _, conv = await direct(stack, upstream)
                    await ui.start(probe, root, url)
                    await ui.wait("select", lambda state: state["ok"], conv=conv)
                    gate.hold_requests.add("send_message")
                    await ui.call("draft", text="提交前中断")
                    assert (await ui.call("send"))["enabled"]
                    await until(lambda: gate.held_requests, "outbox held before commit")
                    first = gate.held_requests[0][1]["params"]["client_id"]
                    assert saved(first) == []
                    proc.kill()
                    assert proc.wait(5) == -signal.SIGKILL
                    gate.hold_requests.clear()
                    gate.held_requests.clear()
                with server() as proc:
                    await until(lambda: saved(first), "original client ID replayed")
                    assert [row[1] for row in saved(first)] == ["提交前中断"]
                    await ui.wait("soak_state", lambda state: state["connected"] and state["ready"])
                    gate.hold.add("send_message")
                    await ui.call("draft", text="提交后确认丢失")
                    assert (await ui.call("send"))["enabled"]
                    await gate.caught("send_message")
                    second = next(rpc["params"]["client_id"] for rpc in reversed(gate.messages) if rpc["method"] == "send_message")
                    committed = saved(second)
                    assert [row[1] for row in committed] == ["提交后确认丢失"]
                    proc.kill()
                    assert proc.wait(5) == -signal.SIGKILL
                    gate.hold.clear()
                    gate.held.clear()
                with server():
                    (journal,) = (root / "data").rglob("tasks.sqlite3")

                    async def drained():
                        with closing(sqlite3.connect(journal)) as sqlite:
                            return not sqlite.execute("SELECT 1 FROM text_outbox").fetchone()

                    await until(drained, "uncertain acknowledgement replayed and retired")
                    assert saved(second) == committed
            finally:
                if hasattr(ui, "proc"):
                    await ui.stop()
    success(admin("--db", db, "check"))
    print("PASS real Qt Outbox after pre-commit and post-commit SIGKILL, identical client IDs, no duplicate or residue")


async def upgrade(root, previous):
    store = Store()
    volume = root / "source-silo"
    db = root / "source.sqlite3"
    original = b"legacy attachment survives migration"
    with store.node(volume) as (api, env):
        async with connected(db, env, server=previous) as (url, stack):
            sender, conv = await direct(stack, url)
            text = await sender.ok("send_message", conversation=conv, client_id=610, text="旧库归档")
            sent = await send_attachment(sender, conv, 611, original)
            await send_attachment(sender, conv, 612, b"retained part", finish=False)
            await sender.ok("pause_attachment", upload=612)
            with sqlite3.connect(db) as sqlite:
                sqlite.execute("UPDATE messages SET created_at=1736942400000 WHERE id=?", (text["id"],))
                key, multipart = sqlite.execute("SELECT object_key,multipart FROM attachment_uploads").fetchone()
            success(admin("--db", db, "archive", "2025-01"))
            assert api.list_parts(Bucket=store.bucket, Key=key, UploadId=multipart)["Parts"][0]["Size"] == 13
        reject_start(db, env, diagnostic=b"Legacy group files")

    point = datetime.now(timezone.utc).isoformat()
    success(admin("--db", db, "backup", root / "rollback"))
    shutil.copytree(volume, root / "rollback-silo")
    migrate(db, "server")
    try:
        migrate(db, "server")
    except sqlite3.OperationalError as error:
        assert "no such trigger" in str(error)
    else:
        raise AssertionError("one-time migration unexpectedly ran twice")
    with store.node(volume) as (api, env):
        async with connected(db, env) as (url, stack):
            sender = await login(stack, url, "a", "a")
            history = await sender.ok("get_messages", conversation=conv, around=text["id"])
            assert any(line["id"] == text["id"] and line["text"] == "旧库归档" for line in history["messages"])
            auth = await sender.ok("get_attachment", conversation=conv, message=sent["id"])
            with urlopen(auth["url"], timeout=2) as response:
                assert response.read() == original
            assert api.list_parts(Bucket=store.bucket, Key=key, UploadId=multipart)["Parts"][0]["Size"] == 13
            assert (await sender.ok("resume_attachment", upload=612))["number"] == 0
            await sender.ok("finish_attachment", upload=612)
            await sender.ok("send_message", conversation=conv, client_id=613, text="升级之后")
    success(admin("restore", root / "rollback", root / "restored"))
    restore_db = root / "restored/chat.sqlite3"
    with store.node(root / "rollback-silo") as (api, env):
        async with connected(restore_db, env, server=previous) as (url, stack):
            sender = await login(stack, url, "a", "a")
            history = (await sender.ok("get_messages", conversation=conv))["messages"]
            assert {line["id"] for line in history} == {text["id"], sent["id"]}
            assert api.list_parts(Bucket=store.bucket, Key=key, UploadId=multipart)["Parts"][0]["Size"] == 13
            auth = await sender.ok("get_attachment", conversation=conv, message=sent["id"])
            with urlopen(auth["url"], timeout=2) as response:
                assert response.read() == original
    with sqlite3.connect(db) as sqlite:
        assert sqlite.execute("SELECT body FROM messages WHERE client_id=613").fetchone() == ("升级之后",)
    success(admin("--db", restore_db, "check"))
    print(f"PASS historical server, offline upgrade, rejected repeat migration and paired rollback to an independent copy at {point}")


async def main(section, previous, probe):
    if section == "outbox":
        with tempfile.TemporaryDirectory(prefix="chat-outbox-crash-") as folder:
            await outbox(Path(folder), probe)
        return
    if section == "upgrade":
        with tempfile.TemporaryDirectory(prefix="chat-upgrade-") as folder:
            await upgrade(Path(folder), previous)
        return
    portable = (startup, objects, archives, restart)
    for case in (*portable, disk_full, readonly_silo):
        if section == case.__name__ or (section is None and case in portable):
            with tempfile.TemporaryDirectory(prefix=f"chat-{case.__name__}-") as folder:
                await case(Path(folder))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("section", choices=("startup", "objects", "archives", "restart", "disk_full", "readonly_silo", "outbox", "upgrade"), nargs="?")
    parser.add_argument("--previous-server", type=Path)
    parser.add_argument("--probe", type=Path)
    options = parser.parse_args()
    if options.section == "upgrade" and options.previous_server is None:
        parser.error("upgrade requires --previous-server")
    if options.section == "outbox" and options.probe is None:
        parser.error("outbox requires --probe")
    asyncio.run(main(options.section, options.previous_server, options.probe))
