"""Check the additional soak actions against the real Qt probe and fixture."""

import argparse
import asyncio
from contextlib import AsyncExitStack, closing, nullcontext
import os
from pathlib import Path
import sqlite3
import tempfile
import time
from types import SimpleNamespace
from unittest.mock import patch

from websockets.asyncio.server import serve

from desktop import Desktop, Gate, until
from fixture import fixture
from isolated import Store, chat, login
from soak_interactions import at_latest, bookmark, draft_roundtrip, forward_text, poll, read_latest, read_peer_latest, reconcile_interactions, visit_latest
from soak_workers import check_live_intents, journal_state, observe_cycle_search, read_records, use_client_connection
from soak_models import ModelAudit


async def run(probe):
    async with fixture() as (database, _login, a, b, direct, _pid):
        group = (await a.ok("create_group", title="验收群", members=[2]))["conversation"]
        message = (await a.ok("send_message", conversation=direct, text="收藏检查", client_id=1001))["id"]
        unread = (await b.ok("send_message", conversation=direct, text="已读检查", client_id=1002))["id"]
        source = (await a.ok("send_message", conversation=group, text="群内消息需要转发", client_id=1003))["id"]
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        with tempfile.TemporaryDirectory(prefix="chat-interactions-") as folder:
            root = Path(folder)
            ui = Desktop()
            peer = Desktop()
            try:
                await ui.start(probe, root / "reader", url, "a", 1, "pass", platform="offscreen")
                await peer.start(probe, root / "peer", url, "b", 2, "pass", platform="offscreen")
                assert (await ui.call("select", conv=direct))["ok"]
                await ui.wait("soak_state", lambda s: any(row["id"] == message for row in s["rows"]))
                intents, observations = {}, {}

                def evidence(event, **fields):
                    target = intents if event == "interaction_intent" else observations
                    target[fields["kind"]] = dict(actor=0, user=1, **fields)

                await ui.wait("soak_state", lambda s: any(row["id"] == unread for row in s["rows"]))
                await read_latest(ui, direct, unread, evidence, time.monotonic() + 15)
                await bookmark(ui, direct, message, evidence, time.monotonic() + 15)
                window = await ui.call("desktop_environment")
                assert not window.get("modalId"), (window.get("modalType"), window.get("modalTitle"))
                after_bookmark = (await b.ok("send_message", conversation=direct, text="收藏后已读检查", client_id=1004))["id"]
                await ui.wait("soak_state", lambda s: any(row["id"] == after_bookmark for row in s["rows"]))
                await read_latest(ui, direct, after_bookmark, evidence, time.monotonic() + 15)
                assert observations["read_latest"]["ok"], observations["read_latest"]
                await draft_roundtrip(ui, direct, group, "保留这个未发草稿 🧪", lambda: journal_state(root / "reader"),
                                      evidence, time.monotonic() + 15)
                assert (await ui.call("select", conv=group))["ok"]
                assert (await peer.call("select", conv=group))["ok"]
                await poll(ui, group, "下次什么时候讨论？ 🧪", evidence, time.monotonic() + 15)
                expected_poll = observations["poll"]
                assert expected_poll["ok"], expected_poll
                await peer.wait("soak_state", lambda state: any(
                    row["id"] == expected_poll["message"] and row["content"] == "poll" and row["sha256"] == expected_poll["sha256"]
                    for row in state["rows"]))
                initial = await ui.wait("soak_state", lambda state: any(row["id"] == source for row in state["rows"]))
                source_row = next(row for row in initial["rows"] if row["id"] == source)
                assert await visit_latest(peer, direct, time.monotonic() + 12)
                assert (await peer.call("soak_state"))["conversation"] == direct

                async def receive_while_selecting():
                    for i in range(8):
                        await b.ok("send_message", conversation=group, text=f"并发到达的消息 {i}", client_id=2000 + i)
                        await asyncio.sleep(0.025)

                await asyncio.gather(forward_text(ui, group, direct, source_row, 1, evidence, time.monotonic() + 15),
                                     receive_while_selecting())
                forwarded = observations["forward_text"]
                assert forwarded["ok"], forwarded
                await peer.wait("soak_state", lambda state: any(row["id"] == forwarded["message"] and row["forwarded_user"] == 1
                                                                for row in state["rows"]))
                with closing(sqlite3.connect(database)) as sql:
                    sql.row_factory = sqlite3.Row
                    roster = [{"actor": 0, "user": 1, "direct": direct, "group": group}]
                    issues, ids = reconcile_interactions(sql, intents, observations, roster)
                    assert not issues and ids == {kind: observations[kind]["message"] for kind in ("poll", "forward_text")}, (issues, observations)
                    incomplete = {"draft_switch": dict(observations["draft_switch"], sha256="wrong")}
                    failures, _ = reconcile_interactions(sql, {"draft_switch": intents["draft_switch"]}, incomplete, roster)
                    assert {issue[1] for issue in failures if len(issue) == 2} == {"draft_restored_digest"}
                    assert any(issue[0] == "bookmark_database" for issue in failures)
                assert observations.keys() == {"bookmark", "draft_switch", "poll", "read_latest", "forward_text"}
                print("PASS real offscreen Qt bookmark, draft switch, poll/vote, read watermark, forward and reconciliation", flush=True)
            finally:
                for client in (peer, ui):
                    if hasattr(client, "proc"):
                        await client.stop()


async def delayed_interactions(probe):
    async with fixture() as (database, _login, a, b, direct, _pid):
        mid = (await a.ok("send_message", conversation=direct, text="延迟收藏状态", client_id=2001))["id"]
        group = (await a.ok("create_group", title="历史回访延时", members=[2]))["conversation"]
        upstream = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        gate = Gate(upstream)
        async with serve(gate.handle, "127.0.0.1", 0) as relay:
            url = f"ws://127.0.0.1:{relay.sockets[0].getsockname()[1]}/ws"
            with tempfile.TemporaryDirectory(prefix="chat-delayed-interactions-") as path:
                ui = Desktop()
                events = {}

                def record(event, **fields):
                    events[event] = dict(actor=0, user=1, **fields)

                try:
                    await ui.start(probe, Path(path), url, "a", 1, "pass", platform="offscreen")
                    assert (await ui.call("select", conv=direct))["ok"]
                    await ui.wait("soak_state", lambda state: any(row["id"] == mid for row in state["rows"]))
                    method = "get_message_bookmark"
                    gate.hold.add(method)

                    async def release_bookmark():
                        await gate.caught(method)
                        await asyncio.sleep(3.65)
                        await gate.release(method)

                    await asyncio.gather(bookmark(ui, direct, mid, record, time.monotonic() + 12), release_bookmark())
                    assert events["interaction_observed"]["ok"], events
                    bookmark_intent, bookmark_result = events["interaction_intent"], events["interaction_observed"]
                    events.clear()

                    async def send_peer_late():
                        await asyncio.sleep(0.8)
                        return (await b.ok("send_message", conversation=direct, text="迟到的已读目标", client_id=2002))["id"]

                    _, peer_id = await asyncio.gather(
                        read_peer_latest(ui, direct, 1, record, time.monotonic() + 12), send_peer_late())
                    assert events["interaction_intent"]["message"] == peer_id and events["interaction_observed"]["ok"], events
                    with closing(sqlite3.connect(database.resolve().as_uri() + "?mode=ro", uri=True)) as sql:
                        issues, _ = reconcile_interactions(
                            sql, {"bookmark": bookmark_intent, "read": events["interaction_intent"]},
                            {"bookmark": bookmark_result, "read": events["interaction_observed"]},
                            [{"actor": 0, "user": 1, "direct": direct}])
                        assert not issues, issues
                    print("PASS real Qt bookmark with held 3.65s state response and natural read of late peer message", flush=True)
                    method = "get_messages"

                    async def delayed_revisit(budget):
                        assert (await ui.call("select", conv=group))["ok"]
                        await ui.wait("soak_state", lambda state: state["conversation"] == group and state["ready"])
                        gate.hold.add(method)

                        async def release_history():
                            await gate.caught(method)
                            await asyncio.sleep(6)
                            await gate.release(method)

                        async def first_observation():
                            ready = await visit_latest(ui, direct, time.monotonic() + budget)
                            return ready, await ui.call("soak_state")

                        result, _ = await asyncio.gather(first_observation(), release_history())
                        return result

                    ready, waiting = await delayed_revisit(60 * (0.985 - 0.90))
                    assert not ready
                    await ui.wait("reading", lambda state: state["ready"] and state["tailLoaded"] and state["scroll"] == state["maximum"])
                    recovered = await ui.call("soak_state")
                    assert await at_latest(ui)
                    assert (waiting["conversation"], waiting["visit"]) == (direct, recovered["visit"])
                    ready, _ = await delayed_revisit(60 / 4)
                    assert ready
                    await ui.wait("soak_state", lambda state: state["conversation"] == direct and state["tail"])
                    print("PASS direct-thread revisit with a six-second history response and bounded in-cycle budget", flush=True)
                finally:
                    if hasattr(ui, "proc"):
                        await ui.stop()


async def staged_interactions(probe, *, recover=True):
    os.environ["CHAT_TEST_WIDGET_FILE_DIALOGS"] = "1"
    with tempfile.TemporaryDirectory(prefix="chat-stage-gate-") as path:
        root = Path(path)
        database = root / "chat.sqlite3"
        with Store().node(root / "silo") as (_, storage), chat(database, storage) as upstream:
            async with AsyncExitStack() as stack:
                a = await login(stack, upstream, "a", "a", register=True)
                b = await login(stack, upstream, "b", "b", register=True)
                await a.ok("send_friend_request", user=2)
                await b.ok("respond_friend_request", user=1, accept=True)
                direct = (await a.ok("open_direct_conversation", user=2))["conversation"]
                group = (await a.ok("create_group", title="冻结门禁", members=[2]))["conversation"]
                early = (await b.ok("send_message", conversation=direct, text="回访前提交", client_id=3101))["id"]
                gate = Gate(upstream)
                listener = await stack.enter_async_context(serve(gate.handle, "127.0.0.1", 0))
                url = f"ws://127.0.0.1:{listener.sockets[0].getsockname()[1]}/ws"
                person = dict(actor=4, user=1, name="a", direct=direct, group=group)
                args = SimpleNamespace(
                    probe=probe, output=root, seed=3601, faults=[], host="gate-C", platform="offscreen",
                    password="pass", start_monotonic=time.monotonic() + 3, cycles=4, interval=5, settle=5,
                    interactions=True, files=True, mutation_writer=None, bundle_plan=None, bundle_gc=False,
                    transfer=False, signal_plan=None, group_plan=None, unread_plan=None, rejoin_plan=None,
                    profile_slot=None,
                )
                log = root / "actor004/events.jsonl"

                def events():
                    return list(read_records(log)) if log.is_file() else []

                async def staged_delivery():
                    gate.hold_requests.update(("finish_attachment", "get_attachment"))
                    await until(lambda: any(req["method"] == "finish_attachment" for _, req in gate.held_requests),
                                "upload must reach finish_attachment")
                    gate.hold.add("get_messages")
                    await gate.caught("get_messages")
                    await until(lambda: any(row["event"] == "revisit_waiting" for row in events()),
                                "the worker must enter its slow revisit branch")
                    if not recover:
                        await until(lambda: any(row["event"] == "revisit_model" for row in events()),
                                    "the worker must resolve the unready visit before hiding it")
                        await gate.release_requests("finish_attachment")
                        await gate.release("get_messages")
                        await gate.release_requests("get_attachment")
                        return None
                    late = (await b.ok("send_message", conversation=direct, text="快照后提交", client_id=3102))["id"]
                    gate.hold.add("finish_attachment")
                    await gate.release_requests("finish_attachment")
                    await gate.caught("finish_attachment")
                    await gate.release("get_messages")
                    await until(lambda: any(row["event"] == "attachment_download_started" for row in events()),
                                "publication must be observed without the held confirmation")
                    await gate.release("finish_attachment")
                    await until(lambda: any(row["event"] == "end_of_load" for row in events()),
                                "the load window must end with the original download in flight")
                    await gate.release_requests("get_attachment")
                    return late

                with patch("soak_workers.attachment_budget", return_value=4) if not recover else nullcontext():
                    _, late = await asyncio.gather(use_client_connection(args, person, asyncio.Event(), url), staged_delivery())
                records = events()
                upload = next(row for row in records if row["event"] == "intent" and row["kind"] == "attachment")
                if not recover:
                    assert any(row["event"] == "attachment_deadline" and row["operation"] == upload["operation"]
                               and row["phase"] == "upload" for row in records)
                    assert not any(row["event"] == "download" for row in records)
                    with closing(sqlite3.connect(database)) as sql:
                        sql.row_factory = sqlite3.Row
                        audit = ModelAudit(sql, lambda row: row["body"], {4: person}, [])
                        audit.read(log)
                        assert any("revisit_not_at_requested_tail" in issue for issue in audit.issues), audit.issues
                    print("PASS real soak worker rejects an expired attachment and a revisit whose response misses the visit")
                    return
                download = next(row for row in records if row["event"] == "download")
                revisit = next(row for row in records if row["event"] == "revisit_model")
                waiting = next(row for row in records if row["event"] == "revisit_waiting")
                assert download["operation"] == upload["operation"] and download["sha256"] == upload["expected"]["sha256"]
                end = next(row for row in records if row["event"] == "end_of_load")
                assert download["monotonic"] > end["monotonic"] > args.start_monotonic + 2 * args.interval
                assert revisit["at_latest"] and revisit["model"]["visit"] == waiting["model"]["visit"]
                assert early in {row["id"] for row in revisit["model"]["rows"]}
                with closing(sqlite3.connect(database)) as sql:
                    sql.row_factory = sqlite3.Row
                    audit = ModelAudit(sql, lambda row: row["body"], {4: person}, [])
                    audit.read(log)
                    assert not audit.issues, audit.issues
                    assert (4, late) in audit.coverage
                    assert sql.execute("SELECT count(*) FROM files WHERE filename=?", (upload["expected"]["name"],)).fetchone()[0] == 1
                    ack = next(row["row"] for row in records if row["event"] == "settled" and row["operation"] == upload["operation"])
                    assert check_live_intents(sql, [(upload, ack, download["sha256"])]) == dict(
                        checked=1, issues=[], needs_evidence=[])
                    assert check_live_intents(sql, [(upload, ack, None)])["needs_evidence"]
                    assert check_live_intents(sql, [(upload, ack, "corrupt")])["issues"] == [
                        [upload["operation"], "attachment_digest_or_size"]]
                    missing = dict(upload, conversation=-1)
                    assert check_live_intents(sql, [(missing, None, None)])["issues"] == [[upload["operation"], "server_count", 0]]
                    sql.execute("SAVEPOINT duplicate")
                    original = sql.execute("SELECT * FROM messages WHERE id=?", (ack["id"],)).fetchone()
                    columns = [key for key in original.keys() if key not in ("id", "client_id")]
                    copy_id = sql.execute(
                        f"INSERT INTO messages ({','.join(columns)},client_id) VALUES ({','.join('?' for _ in columns)},?)",
                        (*(original[key] for key in columns), original["client_id"] + 1),
                    ).lastrowid
                    sql.execute("INSERT INTO message_attachments SELECT ?,object_key FROM message_attachments WHERE message_id=?", (copy_id, ack["id"]))
                    assert check_live_intents(sql, [(upload, ack, download["sha256"])])["issues"] == [[upload["operation"], "server_count", 2]]
                    sql.execute("ROLLBACK TO duplicate")
                print("PASS real soak worker across cycles: delayed publication, held confirmation, natural slow revisit and history causality")


async def forward_near_end(probe):
    async with fixture() as (database, _login, a, b, direct, _pid):
        group = (await a.ok("create_group", title="末周期转发", members=[2]))["conversation"]
        oldest = None
        for i in range(120):
            message = (await b.ok("send_message", conversation=group, text=f"历史 {i}", client_id=4000 + i))["id"]
            if oldest is None:
                oldest = message
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        person = dict(actor=3, user=1, name="a", direct=direct, group=group)
        late = None

        async def return_to_old_page(ui, conversation, target, source, user, record, deadline):
            nonlocal late
            await forward_text(ui, conversation, target, source, user, record, deadline)
            await ui.call("reading", loadAround=oldest)
            await ui.wait("soak_state", lambda state: state["conversation"] == group and state["ready"]
                          and not state["tail"] and state["first"] == oldest)
            late = (await b.ok("send_message", conversation=group, text="转发期间未覆盖的同群消息", client_id=5000))["id"]

        with tempfile.TemporaryDirectory(prefix="chat-forward-tail-") as path:
            root = Path(path)
            args = SimpleNamespace(
                probe=probe, output=root, seed=3602, faults=[], host="gate-A", platform="offscreen",
                password="pass", start_monotonic=time.monotonic() + 3, cycles=3, interval=6, settle=1,
                interactions=True, files=False, mutation_writer=None, bundle_plan=None, bundle_gc=False,
                transfer=False, signal_plan=None, group_plan=None, unread_plan=None, rejoin_plan=None,
                profile_slot=None,
            )
            with patch("soak_workers.forward_text", side_effect=return_to_old_page):
                await use_client_connection(args, person, asyncio.Event(), url)
            log = root / "actor003/events.jsonl"
            records = list(read_records(log))
            turn = "3602-3-1"
            natural = next(row["model"] for row in records if row["event"] == "model" and row["operation"] == turn)
            assert not natural["tail"] and natural["last"] < late, natural
            with closing(sqlite3.connect(database)) as sql:
                sql.row_factory = sqlite3.Row
                audit = ModelAudit(sql, lambda row: row["body"], {3: person}, [])
                audit.read(log)
                assert not audit.issues, audit.issues
                assert (3, late) in audit.coverage, "peer message falls outside the restored old page before the last switch"
                row = next(row for row in records if row["event"] == "forward_source_read")
                assert row["at_latest"] and row["operation"] == turn
                phases = [entry["event"] for entry in records if entry.get("operation") == turn]
                assert phases.index("before_forward") < phases.index("model") < phases.index("forward_source_read")
                assert next(row for row in records if row["event"] == "final_model")["model"]["conversation"] == direct
            print("PASS real worker keeps the old page evidence and separately confirms the source tail before the final switch")


async def search_disconnected(probe):
    async with fixture() as (_database, _login, a, _b, direct, _pid):
        text = "断线时历史搜索"
        message = (await a.ok("send_message", conversation=direct, client_id=7001, text=text))["id"]
        gate = Gate(f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws")
        async with serve(gate.handle, "127.0.0.1", 0) as listener:
            url = f"ws://127.0.0.1:{listener.sockets[0].getsockname()[1]}/ws"
            with tempfile.TemporaryDirectory(prefix="chat-search-disconnect-") as directory:
                ui = Desktop()
                try:
                    await ui.start(probe, Path(directory), url, "a", 1, "pass", platform="offscreen")
                    assert await visit_latest(ui, direct, time.monotonic() + 10)
                    found, _ = await observe_cycle_search(ui, direct, text, message, time.monotonic() + 8)
                    assert found
                    gate.hold_requests.add("get_messages")

                    async def disconnect():
                        await until(lambda: any(request["params"].get("query") == text for _, request in gate.held_requests),
                                    "Qt history search request was held before delivery")
                        await gate.down.close(code=1011)
                        gate.hold_requests.clear()
                        gate.held_requests.clear()

                    result, _ = await asyncio.gather(
                        observe_cycle_search(ui, direct, text, message, time.monotonic() + 8), disconnect())
                    assert result == (False, "dialog_closed"), result
                    await ui.wait("soak_state", lambda state: state["connected"] and state["ready"])
                    assert await visit_latest(ui, direct, time.monotonic() + 10)
                    found, _ = await observe_cycle_search(ui, direct, text, message, time.monotonic() + 8)
                    assert found
                    print("PASS disconnected Qt history search is explicitly unconfirmed; a new search succeeds after reconnect")
                finally:
                    if hasattr(ui, "proc"):
                        await ui.stop()


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("probe", type=Path)
    probe = cli.parse_args().probe
    asyncio.run(run(probe))
    asyncio.run(delayed_interactions(probe))
    asyncio.run(staged_interactions(probe))
    asyncio.run(staged_interactions(probe, recover=False))
    asyncio.run(forward_near_end(probe))
    asyncio.run(search_disconnected(probe))
