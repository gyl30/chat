import asyncio
from contextlib import AsyncExitStack, closing
from pathlib import Path
import signal
import sqlite3
import sys
import tempfile
import time

from websockets.asyncio.server import serve

from desktop import Desktop, Gate, until
from isolated import Store, chat, login
from s3_transport import proxy, save
from soak_history import HistoryFault, history_slot
from soak_interactions import observe, visit_latest
from soak_transfer import (checksum, continue_interrupted_attachment, filename, observe_upload_publication, payload,
                           resume_disconnected_attachment, retry_interrupted_download, select_upload_conversation, upload_slot)
from soak_workers import journal_state


async def check(probe):
    with tempfile.TemporaryDirectory(prefix="chat-paused-restart-") as scratch:
        root = Path(scratch)
        store = Store()
        with store.node(root / "silo") as (api, storage):
            api.create_bucket(Bucket=store.bucket)
            with proxy(storage) as (proxied, faults, seen, _, _, stalled, _), chat(root / "chat.sqlite3", proxied) as url:
                async with AsyncExitStack() as stack:
                    a = await login(stack, url, "a", "a", register=True)
                    b = await login(stack, url, "b", "b", register=True)
                    author, peer = 1, 2
                    await a.ok("send_friend_request", user=peer)
                    await b.ok("respond_friend_request", user=author, accept=True)
                    group = (await a.ok("create_group", title="独立续传校验", members=[peer]))["conversation"]
                    home, ui, entries = root / "client", Desktop(), {}
                    seed = 123
                    gate = Gate(url)
                    server = await stack.enter_async_context(serve(gate.handle, "127.0.0.1", 0))
                    history = HistoryFault(f"ws://127.0.0.1:{server.sockets[0].getsockname()[1]}/ws")
                    qt_url = await stack.enter_async_context(history.start())
                    await ui.start(probe, home, qt_url, "a", author, "pass", platform="offscreen")
                    try:
                        deadline = time.monotonic() + 30
                        assert await visit_latest(ui, group, deadline)

                        def record(event, **fields):
                            assert event not in entries
                            entries[event] = fields
                            print(event, flush=True)

                        async def release_history_after_continue():
                            await gate.caught("get_messages")
                            assert await observe(started_resume, deadline)
                            await gate.release("get_messages")

                        async def started_resume():
                            return any(request["method"] in ("begin_attachment", "resume_attachment")
                                       for request in gate.messages[resume_from:])

                        resume_from = 0
                        release_history = None

                        async def restart():
                            nonlocal resume_from, release_history
                            assert stalled.is_set(), "first real PUT did not reach Silo"
                            ui.proc.kill()
                            assert await asyncio.wait_for(ui.proc.wait(), timeout=8) == -signal.SIGKILL
                            gate.hold.update(("get_conversations", "get_messages"))
                            resume_from = len(gate.messages)
                            await ui.start(probe, home, qt_url, "a", author, "", platform="offscreen")
                            await gate.caught("get_conversations")
                            assert not (await ui.call("select", conv=group))["ok"]

                            async def release_roster():
                                await asyncio.sleep(1)
                                await gate.release("get_conversations")

                            _, restored = await asyncio.gather(release_roster(), select_upload_conversation(ui, group, deadline))
                            assert restored
                            release_history = asyncio.create_task(release_history_after_continue())
                            print("observed login before delayed conversation roster; natural selection recovered", flush=True)

                        faults["PUT multipart"] = "stall-response"
                        gate.hold_requests.add("finish_attachment")
                        client = await upload_slot(ui, home, lambda: journal_state(home), {"group": group}, seed,
                                                   "resume", record, deadline, restart=restart)
                        assert client == entries["transfer_upload_continued"]["client"]
                        assert release_history is not None
                        await release_history
                        assert await visit_latest(ui, group, deadline)
                        await until(lambda: any(request["method"] == "finish_attachment" for _, request in gate.held_requests),
                                    "completion request waits before publication")

                        async def publication():
                            return await observe_upload_publication(ui, lambda: journal_state(home), group, seed, client, record)

                        assert await publication() is None and "transfer_upload_published" not in entries
                        await gate.release_requests("finish_attachment")
                        assert await observe(publication, deadline)
                        mid = entries["transfer_upload_published"]["message"]
                        assert mid, entries
                        print("PASS same-install resume issued before the delayed history reply", flush=True)
                        old, new = (entries[f"transfer_restart_{key}"] for key in ("intent", "observed"))
                        assert old["client"] == new["client"] and old["pid"] != new["pid"]
                        assert old["installation"] == new["installation"]
                        with closing(sqlite3.connect(root / "chat.sqlite3")) as db:
                            records = db.execute("""SELECT m.id,m.client_id,f.filename,f.size,f.checksum FROM messages m
                                   JOIN message_attachments a ON a.message_id=m.id JOIN files f USING(object_key)
                                   WHERE m.sender_id=? AND m.conversation_id=?""", (author, group)).fetchall()
                        data = payload(seed, "resume")
                        assert records == [(mid, old["client"], filename(seed, "resume"), len(data), checksum(data))], records
                        print(f"PASS same-install paused upload after SIGKILL; one exact publication; multipart PUT count={seen['PUT multipart']}")
                        await history_slot(ui, history, group, mid, filename(seed, "resume"), record, time.monotonic() + 12)
                        actual = [event for event in entries if event.startswith("transfer_history_")]
                        assert actual == ["transfer_history_" + phase for phase in ("search_intent", "error", "retried", "empty")], actual
                        print("PASS shared-file query: one scoped error, explicit retry returns exact file, no-match stays blank")

                        path = home / "same-name-after-lost-begin.bin"
                        body = b"one attachment, one upload, after a disconnected begin reply"
                        path.write_bytes(body)
                        gate.hold.add("begin_attachment")
                        await ui.call("queue_file", conv=group, path=str(path))
                        await gate.caught("begin_attachment")
                        pending, = [task for task in journal_state(home)["tasks"] if task["checksum"] == checksum(body)]
                        connection = (await ui.call("soak_state", metadataOnly=True))["connection"]
                        retry_from = len(gate.messages)
                        await gate.down.close(code=1012, reason="isolated test disconnect")
                        gate.hold.discard("begin_attachment")
                        gate.held = [(method, reply) for method, reply in gate.held if method != "begin_attachment"]
                        deadline = time.monotonic() + 18
                        async def continue_after_reconnect():
                            state = await ui.call("soak_state", metadataOnly=True)
                            if not state["connected"] or state["connection"] <= connection:
                                return False
                            return await resume_disconnected_attachment(ui, path.name, after_fault=True)

                        assert await observe(continue_after_reconnect, deadline)
                        published = await ui.wait("soak_state", lambda view: any(
                            row["id"] and row["client_id"] == pending["client"] and
                            row.get("attachment", {}).get("name") == path.name for row in view["rows"]))
                        assert published and not journal_state(home)["tasks"]
                        assert any(
                            (request["method"] == "begin_attachment" and request["params"]["client_id"] == pending["client"])
                            or (request["method"] == "resume_attachment" and request["params"]["upload"] == pending["client"])
                            for request in gate.messages[retry_from:]
                        )
                        with closing(sqlite3.connect(root / "chat.sqlite3")) as db:
                            assert db.execute("SELECT count(*) FROM messages WHERE sender_id=? AND client_id=?",
                                              (author, pending["client"])).fetchone() == (1,)
                        print("PASS real Qt: lost begin reply, connection restored, same task continued once and published once")

                        path = home / "published-without-receipt.bin"
                        path.write_bytes(b"publication must retire the durable local task")
                        gate.hold.update(("begin_attachment", "finish_attachment"))
                        await ui.call("queue_file", conv=group, path=str(path))
                        await gate.caught("begin_attachment")
                        task, = journal_state(home)["tasks"]
                        await gate.release("begin_attachment")
                        await gate.caught("finish_attachment")
                        with closing(sqlite3.connect(root / "chat.sqlite3")) as db:
                            mid, = db.execute("SELECT id FROM messages WHERE sender_id=? AND client_id=?",
                                              (author, task["client"])).fetchone()
                        await gate.down.close(code=1012, reason="committed attachment receipt lost")
                        gate.hold.discard("finish_attachment")
                        gate.held = [(method, reply) for method, reply in gate.held if method != "finish_attachment"]
                        await ui.wait("soak_state", lambda view: view["connected"] and view["ready"]
                                      and any(row["id"] == mid for row in view["rows"]))
                        async def task_retired():
                            return not journal_state(home)["tasks"]

                        assert await observe(task_retired, time.monotonic() + 8), (
                            "committed attachment is in the Qt model but its local task still exists")
                        assert not (await ui.call("transfers"))["resumable"]
                        with closing(sqlite3.connect(root / "chat.sqlite3")) as db:
                            assert db.execute("SELECT count(*) FROM messages WHERE sender_id=? AND client_id=?",
                                              (author, task["client"])).fetchone() == (1,)
                        print("PASS real Qt: recovered committed attachment retires the original local task without resending")

                        path = home / "paused-by-http-failure.bin"
                        path.write_bytes(b"resume after a transport pause with a different label")
                        faults["PUT multipart"] = "lose-two-responses"
                        state = await ui.call("soak_state", metadataOnly=True)
                        item = {"path": path, "resume_connection": state["connection"]}
                        await ui.call("queue_file", conv=group, path=str(path))
                        await ui.wait("transfers", lambda view: any(path.name in label for label in view["resumable"]))
                        task, = journal_state(home)["tasks"]
                        assert not await resume_disconnected_attachment(ui, path.name)
                        assert not await continue_interrupted_attachment(ui, item, state["connection"], 0)
                        await gate.down.close(code=1012, reason="isolated reconnect outside the lane schedule")
                        reconnected = await ui.wait("soak_state", lambda view: view["connected"] and view["ready"]
                                                   and view["connection"] > state["connection"])
                        assert await continue_interrupted_attachment(ui, item, reconnected["connection"], 0), (
                            "an HTTP-paused upload remains resumable after an observed unscheduled reconnect")
                        assert item["resume_connection"] == reconnected["connection"]
                        await ui.wait("soak_state", lambda view: any(row["id"] and row["client_id"] == task["client"]
                                                                     for row in view["rows"]))
                        assert await observe(task_retired, time.monotonic() + 8)
                        with closing(sqlite3.connect(root / "chat.sqlite3")) as db:
                            assert db.execute("SELECT count(*) FROM messages WHERE sender_id=? AND client_id=?",
                                              (author, task["client"])).fetchone() == (1,)
                        print("PASS real Qt: HTTP pause followed by an observed reconnect resumes the original task")

                        mid = next(row["id"] for row in (await ui.call("soak_state"))["rows"]
                                   if row["id"] and row["client_id"] == task["client"])
                        destination = home / "retry-after-disconnect.bin"
                        expected = path.read_bytes()
                        gate.hold_requests.add("get_attachment")
                        await save(ui, home, group, mid, destination.name)
                        await until(lambda: any(request["method"] == "get_attachment" for _, request in gate.held_requests),
                                    "real download authorization request is in flight")
                        await gate.down.close(code=1012, reason="isolated download interruption")
                        gate.hold_requests.clear()
                        gate.held_requests.clear()
                        await ui.wait("soak_state", lambda state: state["connected"] and state["ready"])
                        assert not destination.exists()
                        assert await observe(lambda: retry_interrupted_download(ui, destination), time.monotonic() + 8)
                        await until(destination.is_file, "original download path was retried after reconnect")
                        assert destination.read_bytes() == expected
                        print("PASS interrupted download retry obtains a new authorization and preserves the file digest")

                        for case in ("recall", "cleared"):
                            path = home / (case + "-after-lost-receipt.bin")
                            path.write_bytes(case.encode())
                            gate.hold.update(("begin_attachment", "finish_attachment"))
                            await ui.call("queue_file", conv=group, path=str(path))
                            await gate.caught("begin_attachment")
                            task, = journal_state(home)["tasks"]
                            await gate.release("begin_attachment")
                            await gate.caught("finish_attachment")
                            with closing(sqlite3.connect(root / "chat.sqlite3")) as db:
                                mid, = db.execute("SELECT id FROM messages WHERE sender_id=? AND client_id=?",
                                                  (author, task["client"])).fetchone()
                            ui.proc.kill()
                            assert await asyncio.wait_for(ui.proc.wait(), 5) == -signal.SIGKILL
                            gate.hold.discard("finish_attachment")
                            gate.held = [(method, reply) for method, reply in gate.held if method != "finish_attachment"]
                            path.unlink()
                            if case == "recall":
                                await a.ok("delete_message", conversation=group, message=mid)
                            else:
                                await a.ok("clear_history", conversation=group, through=mid)
                            await ui.start(probe, home, qt_url, "a", author, "", platform="offscreen")
                            assert await select_upload_conversation(ui, group, time.monotonic() + 10)
                            view = await ui.wait("soak_state", lambda state: state["ready"])
                            messages = [row for row in view["rows"] if row["id"] == mid]
                            if case == "recall":
                                assert len(messages) == 1 and messages[0]["deleted"]
                            else:
                                assert not messages
                            assert await observe(task_retired, time.monotonic() + 8)
                        print("PASS real Qt: withdrawn and hidden attachment receipts retire tasks without the original file")
                    finally:
                        await ui.stop()


if __name__ == "__main__":
    asyncio.run(check(sys.argv[1]))
