"""Run sustained message operations through the Qt acceptance probe."""

import argparse
import asyncio
from collections import defaultdict
from contextlib import AsyncExitStack, ExitStack, closing
import hashlib
import json
import os
from pathlib import Path
import random
import secrets
import signal
import sqlite3
import sys
import time

from desktop import Desktop
from fixture import Client, connect
from avatars import JPEG
from group_profiles import png
from soak_interactions import at_latest, bookmark, draft_roundtrip, emit, forward_text, poll, read_peer_latest, reconcile_interactions, visit_latest
from soak_profile import check_profile, run_profile_slot, scheduled_profile
from soak_bundle import BUNDLE_GC_CYCLE, BUNDLE_SLOT, bundle_gc_slot, bundle_plan, bundle_slot, reconcile_bundle
from soak_transfer import TRANSFER_ACTOR, TRANSFER_CYCLES, TRANSFER_DOWNLOAD_CYCLE, download_slot, filename as transfer_filename
from soak_transfer import (continue_interrupted_attachment, observe_retried_download, observe_upload_publication, reconcile_transfer,
                           retry_interrupted_download, select_upload_conversation, upload_slot)
from soak_signals import SIGNAL_CYCLE, SIGNAL_PEER, SIGNAL_WRITER, reconcile_signals, signal_plan, signal_slot
from soak_group_lifecycle import GROUP_CYCLES, GROUP_ROLES, GROUP_TITLE, group_plan, group_slot, reconcile_group
from soak_unread import UNREAD_CYCLES, UNREAD_ROLES, UNREAD_TITLE, reconcile_unread, unread_plan, unread_slot
from soak_rejoin import REJOIN_CYCLES, REJOIN_TITLE, reconcile_rejoin, rejoin_plan, rejoin_slot
from soak_sidebar import FOLDER_NAME
from soak_history import HISTORY_CYCLE, HistoryFault, history_slot
from soak_message_mutations import MUTATION_CYCLES, MUTATION_ROLES, mutation_intent, mutation_slot, reconcile_mutations
from soak_models import HEALTH_INTERVAL, RECOVERY_MARGIN, ModelAudit, model_scope, observation_mode


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_record(log, event, **fields):
    log.write(json.dumps(dict(event=event, utc=time.time(), monotonic=time.monotonic(), **fields)) + "\n")


def read_records(path):
    with path.open() as stream:
        yield from map(json.loads, stream)


def journal_state(root):
    (path,) = (root / "data").rglob("tasks.sqlite3")
    with sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True) as database:
        database.row_factory = sqlite3.Row
        database.execute("BEGIN")
        tasks = [dict(row) for row in database.execute(
            "SELECT user,client,conversation,size,reply,confirmed,number,count,checksum FROM tasks"
        )]
        outbox = [dict(row) for row in database.execute(
            "SELECT user,client,conversation,reply,rejection,markdown,body FROM text_outbox"
        )]
        drafts = [dict(row) for row in database.execute(
            "SELECT user,conversation,revision,reply,markdown,body FROM compose_drafts"
        )]
        (installation,) = database.execute("SELECT substr(secret, 1, 32) FROM installation").fetchone()
        for row in outbox + drafts:
            body = row.pop("body").encode()
            row.update(bytes=len(body), sha256=digest(body))
        return dict(tasks=tasks, outbox=outbox, drafts=drafts, installation=digest(installation.encode()))


async def seed(args):
    actors = []
    async with AsyncExitStack() as stack:
        clients = []
        for actor in range(args.count - args.extra_devices):
            name = f"actor{actor:03}"
            rpc = Client(await stack.enter_async_context(connect(args.url)))
            await rpc.ok("register", username=name, password=args.password)
            login = await rpc.ok(
                "authenticate", username=name, password=args.password,
                device_secret=secrets.token_hex(32),
            )
            clients.append(rpc)
            actors.append(dict(actor=actor, name=name, user=login["user"]))

        async def friend(left, right):
            await clients[left].ok("send_friend_request", user=actors[right]["user"])
            await clients[right].ok(
                "respond_friend_request", user=actors[left]["user"], accept=True
            )

        for offset in range(0, len(actors), args.group_size):
            members = actors[offset:offset + args.group_size]
            if len(members) < 2:
                raise ValueError("a load group must have at least two actors")
            for actor in members[1:]:
                await friend(offset, actor["actor"])
            room = await clients[offset].ok(
                "create_group", title=f"测试会话 {offset}",
                members=[actor["user"] for actor in members[1:]],
            )
            for actor in members:
                actor["group"] = room["conversation"]

        for i in range(0, len(actors), 2):
            if actors[i]["group"] != actors[i + 1]["group"] or i % args.group_size:
                await friend(i, i + 1)
            direct = await clients[i].ok("open_direct_conversation", user=actors[i + 1]["user"])
            for actor in actors[i:i + 2]:
                actor["direct"] = direct["conversation"]
        special_groups = []
        if args.group_lifecycle:
            special_groups.append((tuple(GROUP_ROLES.values()), GROUP_TITLE, "lifecycle_group"))
        if args.unread_navigation:
            special_groups.append((tuple(UNREAD_ROLES.values()), UNREAD_TITLE, "unread_group"))
        for (owner, member), title, key in special_groups:
            await friend(owner, member)
            group = (await clients[owner].ok("create_group", title=title, members=[actors[member]["user"]]))["conversation"]
            for index in (owner, member):
                actors[index][key] = group
        if args.unread_navigation:
            reader = UNREAD_ROLES["reader"]
            await clients[reader].ok("create_conversation_folder", name=FOLDER_NAME)
            folders = (await clients[reader].ok("get_conversations"))["folders"]
            actors[reader]["unread_folder"] = next(folder["id"] for folder in folders if folder["name"] == FOLDER_NAME)
        if args.invite_file:
            owner, member = GROUP_ROLES.values()
            room = (await clients[owner].ok("create_group", title=REJOIN_TITLE, members=[actors[member]["user"]]))["conversation"]
            token = (await clients[owner].ok("create_group_invite", conversation=room))["token"]
            with os.fdopen(os.open(args.invite_file, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as secret:
                secret.write(token)
            for index in (owner, member):
                actors[index]["rejoin_group"] = room
        for rpc in clients:
            await rpc.ok("logout_session")
    for person in actors[:args.extra_devices]:
        actors.append(dict(person, actor=len(actors)))
    args.roster.write_text(json.dumps(actors, indent=2) + "\n")


async def at(deadline):
    await asyncio.sleep(max(0, deadline - time.monotonic()))


async def wait_for_load(deadline, stop):
    if not stop.is_set():
        try:
            await asyncio.wait_for(stop.wait(), timeout=max(0, deadline - time.monotonic()))
        except asyncio.TimeoutError:
            pass
    return not stop.is_set()


async def wait_row(ui, accept, deadline):
    while time.monotonic() < deadline:
        model = await ui.call("soak_state")
        if row := next((row for row in model["rows"] if row["id"] and accept(row)), None):
            return row
        await asyncio.sleep(0.4)
    return None


async def observe_cycle_search(ui, conversation, operation, message, deadline):
    await ui.call("history", conv=conversation, open=True)
    try:
        while time.monotonic() < deadline:
            if (await ui.call("history"))["open"]:
                break
            await asyncio.sleep(0.05)
        else:
            return False, "dialog_not_opened"
        await ui.call("history", query=operation)
        while time.monotonic() < deadline:
            dialog = await ui.call("history")
            if not dialog["open"]:
                return False, "dialog_closed"
            if any(hit["id"] == message for hit in dialog["rows"]):
                return True, dialog["status"]
            await asyncio.sleep(0.4)
        return False, "search_deadline"
    finally:
        await ui.call("history", close=True)


def attachment_budget(size, host, *, download=False):
    rate = (5 if download else 1) if host.endswith("-D") else (20 if download else 5)
    return RECOVERY_MARGIN + 120 + (size * 8 + rate * 1_000_000 - 1) // (rate * 1_000_000)


async def use_client(args, person, stop):
    if args.login_spacing:
        login_at = args.start_monotonic - args.login_lead + person["actor"] * args.login_spacing
        if not await wait_for_load(login_at, stop):
            return
    if args.shared_file_search and person["actor"] == TRANSFER_ACTOR:
        fault = HistoryFault(args.url)
        async with fault.start() as url:
            await use_client_connection(args, person, stop, url, fault)
    else:
        await use_client_connection(args, person, stop, args.url)


async def use_client_connection(args, person, stop, url, history_fault=None):
    actor = person["actor"]
    root = args.output / f"actor{actor:03}"
    for directory in ("data", "config", "cache", "state", "download"):
        (root / directory).mkdir(parents=True, exist_ok=True)
    ui = Desktop()
    rng = random.Random(args.seed + actor)
    faults = [(fault["utc"], fault["utc"] + fault["duration"]) for fault in args.faults]
    fault_windows = [(start, end + RECOVERY_MARGIN) for start, end in faults]

    def restored_fault(started):
        now = time.time()
        if any(begin <= now < end for begin, end in faults):
            return 0
        return max((end for _, end in faults if started <= end <= now), default=0)

    def fault_overlaps(seconds):
        now = time.time()
        return any(now <= end and now + seconds >= start for start, end in fault_windows)

    with ((root / "events.jsonl").open("a", buffering=1) as log,
          (root / "fixtures.jsonl").open("a", buffering=1) as fixtures,
          (root / "client.log").open("ab", buffering=0) as stderr):
        data = dict(actor=actor, user=person["user"], host=args.host)

        def record_evidence(event, **fields):
            write_record(log, event, **(data | fields))
            os.fsync(log.fileno())

        async def observe(*, metadata_only=False):
            return dict(await ui.call("soak_state", metadataOnly=metadata_only), pid=ui.proc.pid, observed_utc=time.time())

        health_guard = asyncio.Lock()
        health_done = asyncio.Event()
        health_task = None

        async def sample_health():
            while not health_done.is_set():
                async with health_guard:
                    write_record(log, "model_health", **data, model=await observe(metadata_only=True))
                now = time.time()
                interval = 1 if any(end <= now <= end + RECOVERY_MARGIN * 2 for _, end in faults) else HEALTH_INTERVAL
                try:
                    await asyncio.wait_for(health_done.wait(), interval)
                except asyncio.TimeoutError:
                    pass

        try:
            await ui.start(
                args.probe, root, url, person["name"], person["user"], args.password,
                native=args.platform != "offscreen", platform=args.platform, stderr=stderr,
            )
            if time.monotonic() > args.start_monotonic:
                raise RuntimeError(f"actor {actor} missed the scheduled ready time")
            write_record(log, "ready", **data, pid=ui.proc.pid, platform=args.platform,
                         load_start_monotonic=args.start_monotonic)
            health_task = asyncio.create_task(sample_health())
            previous_rows = {}
            attachments = {}
            revisits = {}
            previous_scope = None
            observed_bundle = None
            transfer_client = None
            transfer_message = None
            transfer_download = None

            async def inspect_attachments():
                model = await observe() if any("message" not in item for item in attachments.values()) else None
                for operation, item in list(attachments.items()):
                    if time.monotonic() >= item["deadline"]:
                        record_evidence("attachment_deadline", operation=operation, phase="download" if "message" in item else "upload")
                        del attachments[operation]
                        continue
                    path = item["path"]
                    destination = root / "download" / path.name
                    if "message" in item:
                        if destination.is_file():
                            checksum = digest(destination.read_bytes())
                            record_evidence("download", operation=operation, sha256=checksum)
                            if checksum == item["sha256"]:
                                path.unlink()
                                destination.unlink()
                            del attachments[operation]
                        elif (restored := restored_fault(item["download_utc"])) > item.get("retried_after", 0):
                            if (await observe(metadata_only=True))["connected"] and await retry_interrupted_download(ui, destination):
                                item["retried_after"] = restored
                                record_evidence("attachment_download_retried", operation=operation, fault_ended_utc=restored)
                        continue
                    conversation = item["conversation"]
                    if model["conversation"] != conversation:
                        continue
                    row = next((r for r in model["rows"] if r["id"] and r["sender"] == person["user"] and
                                r.get("attachment", {}).get("name") == path.name), None)
                    if row is None:
                        if "client" not in item:
                            tasks = journal_state(root)["tasks"]
                            if task := next((task for task in tasks if task["conversation"] == conversation and
                                            task["checksum"] == item["sha256"]), None):
                                item["client"] = task["client"]
                                record_evidence("attachment_task", operation=operation, client_id=task["client"])
                        if model["connected"]:
                            restored = restored_fault(item["queued_utc"])
                            after_fault = restored > item.get("resumed_after", 0)
                            if await continue_interrupted_attachment(ui, item, model["connection"], restored):
                                record_evidence("attachment_continued_after_disconnect", operation=operation,
                                                fault_ended_utc=restored if after_fault else None,
                                                connection=model["connection"])
                        continue
                    if item.get("client", row["client_id"]) != row["client_id"]:
                        record_evidence("attachment_identity_changed", operation=operation, row=row, client_id=item["client"])
                    record_evidence("settled", operation=operation, row=row)
                    await ui.call("preview", conv=conversation, id=row["id"], filename=path.name, inline=False)
                    await ui.wait("dialogstate", lambda info: info["shown"])
                    await ui.call("dialogstate", save=True, destination=str(destination))
                    await ui.call("dialogstate", close=True)
                    record_evidence("attachment_download_started", operation=operation, row=row)
                    item["message"] = row["id"]
                    item["download_utc"] = time.time()
                    item["deadline"] = time.monotonic() + attachment_budget(item["size"], args.host, download=True)

            async def inspect_revisits():
                if not revisits:
                    return
                state = await observe(metadata_only=True)
                for operation, (deadline, conversation, visit, pid) in list(revisits.items()):
                    same_visit = (state["conversation"], state["visit"], state["pid"]) == (conversation, visit, pid)
                    now = time.monotonic()
                    ready = same_visit and state["connected"] and state["ready"] and state["tail"] and await at_latest(ui)
                    if ready or now >= deadline or not same_visit:
                        model = await observe()
                        record_evidence("revisit_model", operation=operation, at_latest=ready and now < deadline, model=model)
                        del revisits[operation]

            async def observe_until(deadline, *, stop_early=False):
                while time.monotonic() < deadline:
                    await inspect_revisits()
                    if attachments:
                        await inspect_attachments()
                    if not attachments and not revisits:
                        break
                    if stop_early and stop.is_set():
                        return False
                    await at(min(deadline, time.monotonic() + 0.4))
                if stop_early:
                    return await wait_for_load(deadline, stop)
                await at(deadline)

            for number in range(args.cycles):
                start = args.start_monotonic + number * args.interval
                if not await observe_until(start + rng.uniform(0, args.interval * 0.12), stop_early=True):
                    break
                conversation = person["group" if number % 3 != 2 else "direct"]
                operation = f"{args.seed}-{actor}-{number}"
                if args.interactions and number % 3 == 2:
                    requested = time.monotonic()
                    write_record(log, "revisit_intent", **data, operation=operation, conversation=conversation)
                    ready = await visit_latest(ui, conversation, requested + args.interval / 4)
                    state = await observe(metadata_only=not ready)
                    if ready:
                        write_record(log, "revisit_model", **data, operation=operation, at_latest=True, model=state)
                    else:
                        revisits[operation] = (requested + RECOVERY_MARGIN, conversation, state["visit"], state["pid"])
                        write_record(log, "revisit_waiting", **data, operation=operation, model=state)
                anchor = await observe(metadata_only=True)
                if anchor["conversation"] != conversation:
                    await ui.wait("select", lambda state: state["ok"], conv=conversation)
                    anchor = await observe(metadata_only=True)
                await inspect_revisits()
                file = None
                reply = 0
                markdown = False
                if args.files and number % 4 == 1 and (actor + number // 4) % 4 == 0:
                    kind = (number // 4 + actor // 4) % 3
                    if actor == 0 and number == 1:
                        suffix, payload = ".bin", rng.randbytes(16 * 1024 * 1024 + 1)
                    elif kind == 1:
                        suffix, payload = ".png", png((52, 118, 210), extent=96)
                    elif kind == 2:
                        suffix, payload = ".jpg", JPEG
                    else:
                        suffix, payload = ".bin", rng.randbytes(40_960)
                    file = root / (operation + suffix)
                    file.write_bytes(payload)
                    expected = dict(name=file.name, size=len(payload), sha256=digest(payload))
                else:
                    original = f"日常使用 {operation} 🧪 {rng.getrandbits(32):08x}"
                    markdown = (number + actor) % 7 == 3
                    if markdown:
                        original = "**" + original + "**\n\n备注：中英文 Markdown 示例"
                    if (number + actor) % 8 == 6:
                        state = await ui.call("soak_state")
                        target = next((row["id"] for row in reversed(state["rows"])
                                       if row["id"] and not row["deleted"] and row["sender"] != person["user"]), 0)
                        if target and (await ui.call("reply_to", id=target))["reply"]:
                            reply = target
                    expected = dict(bytes=len(original.encode()), sha256=digest(original.encode()),
                                    markdown=markdown, reply=reply)
                    write_record(fixtures, "text", operation=operation, original=original)
                    os.fsync(fixtures.fileno())

                interaction = None
                mutation = args.mutation_writer and actor in MUTATION_ROLES.values() and number in MUTATION_CYCLES
                bundle_actor = actor in (BUNDLE_SLOT["writer"], BUNDLE_SLOT["peer"])
                bundle = args.bundle_plan and number == BUNDLE_SLOT["cycle"] and bundle_actor
                bundle_gc = args.bundle_gc and number == BUNDLE_GC_CYCLE and bundle_actor
                transfer = TRANSFER_CYCLES.get(number) if args.transfer and actor == TRANSFER_ACTOR else None
                signals = args.signal_plan and number == SIGNAL_CYCLE and actor in (SIGNAL_WRITER, SIGNAL_PEER)
                group_phase = GROUP_CYCLES.get(number) if args.group_plan and actor in GROUP_ROLES.values() else None
                unread_phase = UNREAD_CYCLES.get(number) if args.unread_plan else None
                required_role = "writer" if unread_phase in ("prefix", "unread") else "reader"
                if actor != UNREAD_ROLES[required_role]:
                    unread_phase = None
                rejoin_phase = REJOIN_CYCLES.get(number) if args.rejoin_plan and actor in GROUP_ROLES.values() else None
                if (args.interactions and not (mutation or bundle or bundle_gc or transfer or signals or group_phase or unread_phase or rejoin_phase) and not file and args.platform == "offscreen" and args.host.endswith("-A")
                        and (number + actor) % 11 != 7):
                    interaction = {2: "bookmark", 4: "forward_text", 6: "draft_switch", 9: "poll",
                                   11: "read_latest"}.get((number + actor) % 13)
                    if interaction in ("poll", "forward_text") and conversation != person["group"]:
                        interaction = None
                    if interaction == "forward_text" and number - number % 3 + 2 >= args.cycles:
                        interaction = None
                write_record(log, "intent", **data, operation=operation, conversation=conversation,
                             kind="attachment" if file else "text", expected=expected, interaction=interaction)
                os.fsync(log.fileno())
                if file:
                    budget = attachment_budget(expected["size"], args.host)
                    attachments[operation] = dict(path=file, conversation=conversation, size=expected["size"],
                                                  sha256=expected["sha256"], queued_utc=time.time(),
                                                  resume_connection=anchor["connection"],
                                                  deadline=time.monotonic() + budget)
                    record_evidence("attachment_queued", operation=operation, budget_seconds=budget)
                    await ui.call("queue_file", conv=conversation, path=str(file))
                else:
                    await ui.call("draft", text=original, markdown=markdown)
                    result = await ui.call("send")
                    if not result["enabled"]:
                        write_record(log, "send_disabled", **data, operation=operation)

                def matches(row):
                    return row["sender"] == person["user"] and row["sha256"] == expected["sha256"]

                row = None
                if file:
                    await inspect_attachments()
                else:
                    row = await wait_row(ui, matches, start + args.interval * 0.67)
                    write_record(log, "settled" if row else "pending", **data,
                                 operation=operation, row=row)

                if (row and not (mutation or bundle or bundle_gc or transfer or signals or group_phase or unread_phase or rejoin_phase)
                        and not file and (number + actor) % 11 == 7
                        and time.monotonic() < start + args.interval * 0.73
                        and not fault_overlaps(start + args.interval * 0.88 - time.monotonic())):
                    write_record(log, "search_intent", **data, operation=operation,
                                 conversation=conversation, message_id=row["id"])
                    matched, status = await observe_cycle_search(
                        ui, conversation, operation, row["id"], start + args.interval * 0.88)
                    if matched:
                        write_record(log, "search_match", **data, operation=operation, message_id=row["id"])
                    else:
                        write_record(log, "search_unconfirmed", **data, operation=operation, status=status)

                return_from_forward = False
                if interaction and row and not stop.is_set():
                    record = emit(write_record, log, actor, person["user"], operation)
                    deadline = start + args.interval * 0.88
                    if interaction == "bookmark":
                        await bookmark(ui, conversation, row["id"], record, deadline)
                    elif interaction == "poll":
                        await poll(ui, conversation, "下次什么时候讨论？ " + operation, record, deadline)
                    elif interaction == "forward_text":
                        write_record(log, "before_forward", **data, operation=operation, anchor=anchor, model=await observe())
                        await forward_text(ui, conversation, person["direct"], row, person["user"], record, deadline)
                        return_from_forward = True
                    elif interaction == "read_latest":
                        await read_peer_latest(ui, conversation, person["user"], record, deadline)
                    else:
                        alternate = person["direct"] if conversation == person["group"] else person["group"]
                        await draft_roundtrip(ui, conversation, alternate, "未发送草稿 " + operation,
                                              lambda: journal_state(root), record, deadline)
                        write_record(log, "before_planned_read", **data, operation=operation, model=await observe())
                        read_tail = await visit_latest(ui, conversation, deadline)
                        write_record(log, "planned_read", **data, operation=operation, conversation=conversation, at_latest=read_tail)

                slot = args.profile_slot
                if slot and number == slot["cycle"] and actor in (slot["writer"]["actor"], slot["peer"]["actor"]) and not stop.is_set():
                    await run_profile_slot(ui, slot, actor, root / "profile-input.png", record_evidence, start, args.interval)

                if mutation and not stop.is_set():
                    writer = args.mutation_writer
                    await mutation_slot(ui, mutation_intent(args.seed, number, writer), writer["user"],
                                        actor == writer["actor"], record_evidence, start, args.interval)

                if (bundle or bundle_gc) and not stop.is_set():
                    if bundle_gc:
                        await bundle_gc_slot(ui, args.bundle_plan, actor, observed_bundle, record_evidence, start + args.interval * 0.88)
                    else:
                        observed_bundle = await bundle_slot(ui, args.bundle_plan, actor, root, record_evidence, start, args.interval)

                if transfer and not stop.is_set():
                    deadline = start + args.interval * 0.88
                    if transfer == "download":
                        try:
                            if transfer_client and await visit_latest(ui, person["group"], deadline):
                                if not transfer_message:
                                    transfer_message = await observe_upload_publication(
                                        ui, lambda: journal_state(root), person["group"], args.seed, transfer_client, record_evidence)
                                if transfer_message:
                                    transfer_download = await download_slot(
                                        ui, root, person["group"], transfer_message, args.seed, record_evidence, deadline)
                        finally:
                            await visit_latest(ui, conversation, start + args.interval * 0.92)
                    else:
                        async def restart_transfer():
                            async with health_guard:
                                ui.proc.kill()
                                if await asyncio.wait_for(ui.proc.wait(), timeout=8) != -signal.SIGKILL:
                                    raise RuntimeError(f"actor {actor} did not exit with SIGKILL")
                                await ui.start(args.probe, root, url, person["name"], person["user"],
                                               "", platform=args.platform, stderr=stderr)
                            if not await select_upload_conversation(ui, person["group"], deadline):
                                raise RuntimeError(f"actor {actor} did not regain its upload conversation")

                        restart = restart_transfer if args.restart_paused_upload and transfer == "resume" else None
                        result = await upload_slot(ui, root, lambda: journal_state(root), person, args.seed, transfer,
                                                   record_evidence, deadline, restart=restart)
                        if transfer == "resume":
                            transfer_client = result

                if history_fault and number == HISTORY_CYCLE and not stop.is_set():
                    deadline = start + args.interval * 0.88
                    await history_slot(ui, history_fault, person["group"], transfer_message,
                                       transfer_filename(args.seed, "resume"), record_evidence, deadline)

                if signals and not stop.is_set():
                    await signal_slot(ui, args.signal_plan, actor == SIGNAL_WRITER, record_evidence, start + args.interval * 0.88)

                if group_phase and not stop.is_set():
                    await group_slot(ui, args.group_plan, group_phase, actor == GROUP_ROLES["owner"],
                                     record_evidence, start + args.interval * 0.88)

                if unread_phase and not stop.is_set():
                    await unread_slot(ui, args.unread_plan, unread_phase, record_evidence, start + args.interval * 0.88)

                if rejoin_phase and not stop.is_set():
                    await rejoin_slot(ui, args.rejoin_plan, rejoin_phase, actor == GROUP_ROLES["owner"],
                                      args.rejoin_invite, record_evidence, start + args.interval * 0.88)

                if transfer_download and not stop.is_set():
                    transfer_download = await observe_retried_download(ui, transfer_download, record_evidence)

                await observe_until(start + args.interval * 0.90)
                if transfer_client and not transfer_message and number < TRANSFER_DOWNLOAD_CYCLE:
                    transfer_message = await observe_upload_publication(
                        ui, lambda: journal_state(root), person["group"], args.seed, transfer_client, record_evidence)
                model = await observe()
                rows = model.pop("rows")
                scope = model_scope(model)
                reset = scope != previous_scope
                if reset:
                    previous_rows.clear()
                changed = [row for row in rows if not row["id"] or previous_rows.get(row["id"]) != row]
                current = {row["id"]: row for row in rows if row["id"]}
                if len(current) != sum(bool(row["id"]) for row in rows):
                    raise ValueError("duplicate persisted message in active Qt model")
                write_record(log, "model", **data, operation=operation, model=model, anchor=anchor,
                             mode=observation_mode(anchor, model), reset=reset, rows=changed,
                             removed=sorted(previous_rows.keys() - current.keys()))
                previous_rows, previous_scope = current, scope
                if return_from_forward and not stop.is_set():
                    read_tail = await visit_latest(ui, conversation, start + args.interval * 0.98)
                    record_evidence("forward_source_read", operation=operation, at_latest=read_tail, model=await observe())
                if not stop.is_set() and args.platform == "offscreen" and args.host.endswith("-A") and actor % 12 == 0 and number % 41 == 7:
                    installation = journal_state(root)["installation"]
                    async with health_guard:
                        previous = ui.proc.pid
                        await ui.call("quit")
                        if await asyncio.wait_for(ui.proc.wait(), timeout=10):
                            raise RuntimeError(f"actor {actor} failed to exit cleanly for device restart")
                        await ui.start(args.probe, root, url, person["name"], person["user"],
                                       "", platform=args.platform, stderr=stderr)
                    if installation != journal_state(root)["installation"]:
                        raise RuntimeError(f"actor {actor} changed installation during restart")
                    write_record(log, "restart", **data, previous_pid=previous, pid=ui.proc.pid)
            await observe_until(args.start_monotonic + args.interval * args.cycles, stop_early=True)
            write_record(log, "end_of_load", **data, interrupted=stop.is_set(), model=await observe())
            write_record(log, "end_of_load_journal", **data, **journal_state(root))
            settle_end = time.monotonic() + args.settle
            await observe_until(settle_end)
            await inspect_revisits()
            if attachments:
                await inspect_attachments()
            for operation in attachments:
                record_evidence("attachment_unobserved", operation=operation)
            health_done.set()
            await health_task
            health_task = None
            final = await observe()
            write_record(log, "final_model", **data, model=final)
            write_record(log, "final_journal", **data, **journal_state(root))
            await ui.call("quit")
            exit_code = await asyncio.wait_for(ui.proc.wait(), timeout=10)
            write_record(log, "exit", **data, code=exit_code)
            if exit_code:
                raise RuntimeError(f"Qt actor {actor} exited with {exit_code}")
        except Exception as error:
            write_record(log, "actor_error", **data, category=type(error).__name__)
            raise
        finally:
            try:
                if health_task is not None:
                    health_done.set()
                    await health_task
            finally:
                if hasattr(ui, "proc"):
                    await ui.stop()


async def run(args):
    args.faults = []
    if args.fault_plan:
        args.faults = [fault for fault in json.loads(args.fault_plan.read_text())
                       if args.host == f"{fault['node']}-" + {"1": "B", "2": "C", "3": "D"}[fault["lane"]]]
    args.start_monotonic = time.monotonic() + (args.start - time.time())
    if marker := os.environ.get("CHAT_SOAK_WORKER_PID_FILE"):
        with Path(marker).open("x") as output:
            output.write(f"{os.getpid()}\n")
    actors = json.loads(args.roster.read_text())
    args.profile_slot = scheduled_profile(actors, args.seed) if args.profile_avatar else None
    args.bundle_plan = bundle_plan(actors, args.seed) if args.bundle else None
    args.signal_plan = signal_plan(actors) if args.signals else None
    args.group_plan = group_plan(actors, args.seed) if args.group_lifecycle else None
    args.unread_plan = unread_plan(actors, args.seed) if args.unread_navigation else None
    args.rejoin_plan = rejoin_plan(actors, args.seed) if args.rejoin else None
    args.rejoin_invite = args.invite_file.read_text() if args.invite_file else None
    args.mutation_writer = next(person for person in actors if person["actor"] == MUTATION_ROLES["writer"]) if args.mutations else None
    selected = set(args.actors)
    actors = [actor for actor in actors if actor["actor"] in selected]
    if len(actors) != len(selected):
        raise ValueError("missing actor configuration")
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    loop.add_signal_handler(signal.SIGUSR1, stop.set)
    try:
        results = await asyncio.gather(*(use_client(args, actor, stop) for actor in actors), return_exceptions=True)
    finally:
        loop.remove_signal_handler(signal.SIGUSR1)
    failures = [result for result in results if result is not None]
    for failure in failures:
        print(type(failure).__name__, str(failure), flush=True)
    return int(bool(failures))


def intent_checks(item, row, ack, downloaded):
    expected = item["expected"]
    operation = item["operation"]
    if ack and (ack["client_id"] != row["client_id"] or ack["id"] != row["id"] or
                ack.get("conversation") != item["conversation"]):
        yield [operation, "sender_identifiers_differ"]
    if item["kind"] == "attachment":
        if (row["file_size"], row["file_checksum"], downloaded) != (expected["size"], expected["sha256"], expected["sha256"]):
            yield [operation, "attachment_digest_or_size"]
    elif bool(row["markdown"]) != expected.get("markdown", False) or (row["reply_to_id"] or 0) != expected.get("reply", 0):
        yield [operation, "server_text_metadata"]


def check_live_intents(conn, items):
    issues, needs_evidence = [], []
    conn.row_factory = sqlite3.Row
    for item, ack, downloaded in items:
        file = item["kind"] == "attachment"
        rows = conn.execute("""
            SELECT m.*, f.size AS file_size, f.checksum AS file_checksum, f.filename
            FROM messages m LEFT JOIN message_attachments a ON a.message_id=m.id
            LEFT JOIN files f ON f.object_key=a.object_key
            WHERE m.conversation_id=? AND m.sender_id=? AND NOT m.deleted
            AND (instr(m.body, ?) > 0 OR f.filename=? OR m.archive_key IS NOT NULL)
        """, (item["conversation"], item["user"], item["operation"],
              item["expected"].get("name"))).fetchall()
        if any(row["archive_key"] and not file for row in rows):
            needs_evidence.append([item["operation"], "archive_requires_final_snapshot"])
            continue
        matched = [row for row in rows if (row["filename"] == item["expected"]["name"] if file
                   else digest(row["body"].encode()) == item["expected"]["sha256"])]
        if len(matched) != 1:
            issues.append([item["operation"], "server_count", len(matched)])
            continue
        for issue in intent_checks(item, matched[0], ack, downloaded):
            if issue[1] == "attachment_digest_or_size" and downloaded is None and (
                    matched[0]["file_size"], matched[0]["file_checksum"]) == (item["expected"]["size"], item["expected"]["sha256"]):
                needs_evidence.append(issue)
            else:
                issues.append(issue)
        if not ack:
            needs_evidence.append([item["operation"], "no_sender_confirmation_in_batch"])
    return dict(issues=issues, needs_evidence=needs_evidence, checked=len(items))


def reconcile(args):
    sys.path.append(str(Path(__file__).resolve().parents[1]))
    from chat_admin import archive_path, connect as sqlite_connect

    with ExitStack() as scope:
        conn = scope.enter_context(closing(sqlite_connect(args.snapshot, "ro")))
        months = {}

        def archived_body(row):
            if not row["archive_key"]:
                return row["body"]
            key = row["archive_key"]
            if key not in months:
                months[key] = scope.enter_context(closing(sqlite_connect(archive_path(args.snapshot, key), "ro")))
            stored = months[key].execute("SELECT body FROM messages WHERE id=?", (row["id"],)).fetchone()
            if not stored:
                raise ValueError(f"archived message {row['id']} missing from its registered month")
            return stored[0]

        return compare(args, conn, archived_body)


def compare(args, conn, body):
    conn.row_factory = sqlite3.Row
    roster = json.loads(args.roster.read_text())
    intents = {}
    results = {}
    downloads = {}
    attachment_issues = []
    people = {person["actor"]: person for person in roster}
    presence = {person["actor"]: dict(intents=0, reads=0) for person in roster}
    planned_cycles, observed_cycles = defaultdict(set), defaultdict(set)
    installations = {}
    residual = {}
    interaction_intents = {}
    interaction_observations = {}
    profile_evidence, mutation_evidence, bundle_evidence, transfer_evidence = {}, {}, {}, {}
    signal_evidence, group_evidence, unread_evidence, rejoin_evidence = {}, {}, {}, {}
    logs = sorted(args.logs.rglob("events.jsonl"))
    for path in logs:
        for entry in read_records(path):
            event = entry["event"]
            if event == "intent":
                key = entry["operation"]
                if key in intents:
                    raise ValueError(f"duplicate independent intent: {key}")
                intents[key] = entry
                planned_cycles[entry["actor"]].add(key)
                presence[entry["actor"]]["intents"] += 1
            elif event in ("interaction_intent", "interaction_observed"):
                records = interaction_intents if event == "interaction_intent" else interaction_observations
                key = entry["operation"]
                if key in records:
                    raise ValueError(f"duplicate {event}: {key}")
                records[key] = entry
            elif event in ("profile_intent", "profile_observation", "profile_peer"):
                if event in profile_evidence:
                    raise ValueError(f"duplicate {event}")
                profile_evidence[event] = entry
            elif event.startswith("rejoin_"):
                if event in rejoin_evidence:
                    raise ValueError(f"duplicate {event}")
                rejoin_evidence[event] = entry
            elif event.startswith("unread_"):
                if event in unread_evidence:
                    raise ValueError(f"duplicate {event}")
                unread_evidence[event] = entry
            elif event.startswith("group_"):
                if event in group_evidence:
                    raise ValueError(f"duplicate {event}")
                group_evidence[event] = entry
            elif event.startswith("signal_"):
                if event in signal_evidence:
                    raise ValueError(f"duplicate {event}")
                signal_evidence[event] = entry
            elif event.startswith("transfer_"):
                key = event + ":" + entry["purpose"] if event == "transfer_upload_intent" else event
                if key in transfer_evidence:
                    raise ValueError(f"duplicate {key}")
                transfer_evidence[key] = entry
            elif event.startswith("bundle_"):
                if event in bundle_evidence:
                    raise ValueError(f"duplicate {event}")
                bundle_evidence[event] = entry
            elif event.startswith("mutation_"):
                records = mutation_evidence.setdefault(entry["operation"], {})
                if event in records:
                    raise ValueError(f"duplicate {event} for {entry['operation']}")
                records[event] = entry
            elif event == "settled":
                results[entry["operation"]] = entry["row"]
            elif event in ("attachment_deadline", "attachment_unobserved", "attachment_identity_changed"):
                attachment_issues.append([entry["operation"], event, entry.get("phase")])
            elif event == "download":
                downloads[entry["operation"]] = entry["sha256"]
            elif event == "model":
                presence[entry["actor"]]["reads"] += 1
                observed_cycles[entry["actor"]].add(entry.get("operation"))
            elif event == "final_journal":
                if installation := entry.get("installation"):
                    installations[entry["actor"]] = installation
                residual[entry["actor"]] = {field: len(entry[field]) for field in ("outbox", "tasks", "drafts")}

    network = args.logs / "network-observed.json"
    observed_faults = json.loads(network.read_text()) if network.is_file() else []
    audit = ModelAudit(conn, body, people, observed_faults, require_health=args.cycles is not None)
    for path in logs:
        audit.read(path)
    incomplete = audit.incomplete | (people.keys() - audit.seen_actors)
    candidates = defaultdict(list)
    for row, checksum in audit.rows.values():
        if not row["deleted"]:
            scope = row["conversation_id"], row["sender_id"]
            candidates[(*scope, "text", checksum)].append(row)
            if row["filename"] is not None:
                candidates[(*scope, "attachment", row["filename"])].append(row)
    matched_ids = set()
    issues, added = reconcile_interactions(conn, interaction_intents, interaction_observations, roster, body)
    issues.extend(audit.issues)
    issues.extend(attachment_issues)
    if (fault_plan := args.logs / "faults.json").is_file():
        fields = ("id", "node", "lane", "utc", "mode", "duration")
        planned_faults = json.loads(fault_plan.read_text())
        if [tuple(e[key] for key in fields) for e in planned_faults] != [tuple(e[key] for key in fields) for e in observed_faults]:
            issues.append(["model_network_evidence_insufficient"])
    if len(set(added.values())) != len(added):
        issues.append(["secondary_operations_reused_message_ids"])
    for operation, message in added.items():
        intent = interaction_intents[operation]
        forwarded = intent["kind"] == "forward_text"
        target = intent["target"] if forwarded else intent["conversation"]
        scope = "direct" if forwarded else "group"
        for peer in roster:
            if peer["actor"] != intent["actor"] and peer[scope] == target:
                if peer["actor"] not in incomplete and (peer["actor"], message) not in audit.coverage:
                    issues.append([operation, "interaction_peer_model", peer["actor"]])
    planned = {key: item["interaction"] for key, item in intents.items() if item.get("interaction")}
    actual = {key: item["kind"] for key, item in interaction_intents.items()}
    if planned != actual:
        issues.append(["interaction_plan_mismatch", sorted(planned.items() - actual.items()),
                       sorted(actual.items() - planned.items())])
    if args.cycles:
        for actor, counts in presence.items():
            if any(count != args.cycles for count in counts.values()):
                issues.append(["actor", actor, "missing_activity", counts])
            if actor not in incomplete and observed_cycles[actor] != planned_cycles[actor]:
                issues.append(["actor", actor, "cycle_model_does_not_match_intents"])
            if actor not in installations or any(residual.get(actor, {}).values()):
                issues.append(["actor", actor, "unexpected_or_missing_journal", residual.get(actor)])
            if actor not in incomplete and actor not in audit.final_actors:
                issues.append(["actor", actor, "missing_final_model"])
        if len(set(installations.values())) != len(roster):
            issues.append(["installation_count", len(set(installations.values())), len(roster)])
    for key, item in intents.items():
        conversation, user = item["conversation"], item["user"]
        expected = item["expected"]
        file = item["kind"] == "attachment"
        true_rows = candidates[conversation, user, item["kind"], expected["name"] if file else expected["sha256"]]
        if len(true_rows) != 1:
            issues.append([key, "server_count", len(true_rows)])
            continue
        stored = true_rows[0]
        matched_ids.add(stored["id"])
        if planned.get(key) in ("bookmark", "forward_text"):
            identifier = "source" if planned[key] == "forward_text" else "message"
            if interaction_intents.get(key, {}).get(identifier) != stored["id"]:
                issues.append([key, "interaction_target_differs_from_planned_message"])
        ack = results.get(key)
        if item["actor"] not in incomplete and (item["actor"], stored["id"]) not in audit.coverage:
            issues.append([key, "missing_from_sending_qt_model"])
        if ack and item["actor"] in incomplete and "conversation" not in ack:
            ack = dict(ack, conversation=conversation)
        issues.extend(intent_checks(item, stored, ack, downloads.get(key)))
        for peer in roster:
            if peer["actor"] != item["actor"] and conversation in (peer["direct"], peer["group"]):
                if peer["actor"] not in incomplete and (peer["actor"], stored["id"]) not in audit.coverage:
                    issues.append([key, "peer_model", peer["actor"]])
    mutation_ids = {}
    if args.mutation_seed is not None:
        mutation_ids, mutation_issues = reconcile_mutations(conn, args.mutation_seed, roster, mutation_evidence)
        issues.extend(mutation_issues)
    elif mutation_evidence:
        issues.append(["unplanned_mutation_evidence"])
    bundle_ids = set()
    if args.bundle_seed is not None:
        observations = None
        if args.bundle_gc_audit is not None:
            observations = [json.loads(line) for line in args.bundle_gc_audit.read_text().splitlines()] if args.bundle_gc_audit.is_file() else []
        bundle_ids, bundle_issues = reconcile_bundle(conn, bundle_plan(roster, args.bundle_seed), bundle_evidence, observations)
        issues.extend(bundle_issues)
    elif bundle_evidence:
        issues.append(["unplanned_bundle_evidence"])
    transfer_id = None
    if args.transfer_seed is not None:
        transfer_id, transfer_issues = reconcile_transfer(conn, people[TRANSFER_ACTOR], args.transfer_seed, transfer_evidence,
                                                          restart=args.restart_paused_upload, history=args.shared_file_search)
        issues.extend(transfer_issues)
    elif transfer_evidence:
        issues.append(["unplanned_transfer_evidence"])
    explained = matched_ids | set(added.values()) | set(mutation_ids.values()) | bundle_ids
    if transfer_id:
        explained.add(transfer_id)
    signal_id = None
    if args.signals:
        signal_id, signal_issues = reconcile_signals(conn, signal_plan(roster), signal_evidence)
        issues.extend(signal_issues)
        if signal_id:
            explained.add(signal_id)
    elif signal_evidence:
        issues.append(["unplanned_signal_evidence"])
    group_ids = set()
    if args.group_seed is not None:
        group_ids, group_issues = reconcile_group(conn, group_plan(roster, args.group_seed), group_evidence)
        issues.extend(group_issues)
        explained |= group_ids
    elif group_evidence:
        issues.append(["unplanned_group_evidence"])
    unread_ids = set()
    if args.unread_seed is not None:
        unread_ids, unread_issues = reconcile_unread(conn, unread_plan(roster, args.unread_seed), unread_evidence)
        issues.extend(unread_issues)
        explained |= unread_ids
    elif unread_evidence:
        issues.append(["unplanned_unread_evidence"])
    rejoin_ids = set()
    if args.rejoin_seed is not None:
        rejoin_ids, rejoin_issues = reconcile_rejoin(conn, rejoin_plan(roster, args.rejoin_seed), rejoin_evidence)
        issues.extend(rejoin_issues)
        explained |= rejoin_ids
    elif rejoin_evidence:
        issues.append(["unplanned_rejoin_evidence"])
    unaccounted = [row["id"] for row in conn.execute("SELECT id FROM messages") if row["id"] not in explained]
    if unaccounted:
        issues.append(["unplanned_messages", unaccounted])
    interactions = {kind: sum(value == kind for value in actual.values()) for kind in sorted(set(actual.values()))}
    for action in mutation_ids:
        interactions[action] = 1
    if args.bundle_seed is not None:
        interactions["bundle_retained_download"] = int(bool(bundle_ids))
        if args.bundle_gc_audit is not None:
            interactions["bundle_silo_gc"] = int(bool(bundle_ids))
    if args.transfer_seed is not None:
        if args.restart_paused_upload:
            interactions["same_install_upload_restart"] = int(bool(transfer_id))
        if args.shared_file_search:
            interactions["shared_file_search_error_and_retry"] = int(bool(transfer_id))
        interactions.update(upload_pause_continue=int(bool(transfer_id)), upload_cancel=int(bool(transfer_id)),
                            download_cancel_retry=int(bool(transfer_id)))
    if args.signals:
        interactions.update(structured_mention=int(bool(signal_id)), emoji_reaction=int(bool(signal_id)))
    if args.group_seed is not None:
        interactions.update(group_mute_permission=int(bool(group_ids)), group_clear=int(bool(group_ids)))
    if args.unread_seed is not None:
        interactions["unread_navigation"] = int(bool(unread_ids))
        interactions["search_pagination"] = int(bool(unread_ids))
        interactions["conversation_folder_visibility"] = int(bool(unread_ids))
    if args.rejoin_seed is not None:
        interactions["group_leave_rejoin"] = int(bool(rejoin_ids))
    if args.profile_seed is not None:
        profile_issues = check_profile(conn, scheduled_profile(roster, args.profile_seed), profile_evidence)
        issues.extend(profile_issues)
        interactions["profile_avatar"] = int(not profile_issues)
    elif profile_evidence:
        issues.append(["profile_avatar", "unplanned_evidence"])
    print(json.dumps(dict(intents=len(intents), committed=len(matched_ids), activity=presence,
                          interactions=interactions, observation_modes=audit.modes,
                          insufficient_model_evidence=sorted(incomplete), issues=issues), indent=2))
    return int(not intents or bool(issues) or bool(incomplete))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    setup = commands.add_parser("seed")
    setup.add_argument("url")
    setup.add_argument("roster", type=Path)
    setup.add_argument("count", type=int)
    setup.add_argument("--group-size", type=int, default=4)
    setup.add_argument("--extra-devices", type=int, default=0)
    setup.add_argument("--group-lifecycle", action="store_true")
    setup.add_argument("--unread-navigation", action="store_true")
    setup.add_argument("--invite-file", type=Path)
    load = commands.add_parser("run")
    load.add_argument("url")
    load.add_argument("roster", type=Path)
    load.add_argument("probe", type=Path)
    load.add_argument("output", type=Path)
    load.add_argument("--actors", nargs="+", type=int, required=True)
    load.add_argument("--host", required=True)
    load.add_argument("--platform", choices=("offscreen", "xcb", "wayland"), default="offscreen")
    load.add_argument("--cycles", type=int, required=True)
    load.add_argument("--interval", type=int, default=120)
    load.add_argument("--start", type=float, required=True)
    load.add_argument("--login-lead", type=float, default=0)
    load.add_argument("--login-spacing", type=float, default=0)
    load.add_argument("--seed", type=int, required=True)
    load.add_argument("--settle", type=int, default=0, help="seconds after load stops before exporting settled state")
    load.add_argument("--files", action="store_true")
    load.add_argument("--fault-plan", type=Path)
    load.add_argument("--interactions", action="store_true")
    load.add_argument("--profile-avatar", action="store_true")
    load.add_argument("--mutations", action="store_true")
    load.add_argument("--bundle", action="store_true")
    load.add_argument("--bundle-gc", action="store_true")
    load.add_argument("--transfer", action="store_true")
    load.add_argument("--restart-paused-upload", action="store_true")
    load.add_argument("--shared-file-search", action="store_true")
    load.add_argument("--signals", action="store_true")
    load.add_argument("--group-lifecycle", action="store_true")
    load.add_argument("--unread-navigation", action="store_true")
    load.add_argument("--rejoin", action="store_true")
    load.add_argument("--invite-file", type=Path)
    live = commands.add_parser("live-intents")
    live.add_argument("snapshot", type=Path)
    check = commands.add_parser("reconcile")
    check.add_argument("logs", type=Path)
    check.add_argument("roster", type=Path)
    check.add_argument("snapshot", type=Path)
    check.add_argument("--cycles", type=int)
    check.add_argument("--profile-seed", type=int)
    check.add_argument("--mutation-seed", type=int)
    check.add_argument("--bundle-seed", type=int)
    check.add_argument("--bundle-gc-audit", type=Path)
    check.add_argument("--transfer-seed", type=int)
    check.add_argument("--restart-paused-upload", action="store_true")
    check.add_argument("--shared-file-search", action="store_true")
    check.add_argument("--signals", action="store_true")
    check.add_argument("--group-seed", type=int)
    check.add_argument("--unread-seed", type=int)
    check.add_argument("--rejoin-seed", type=int)
    args = parser.parse_args()
    if args.action == "live-intents":
        with closing(sqlite3.connect(args.snapshot.resolve().as_uri() + "?mode=ro", uri=True)) as conn:
            conn.execute("BEGIN")
            print(json.dumps(check_live_intents(conn, json.load(sys.stdin))))
        return 0
    if args.action == "reconcile":
        return reconcile(args)
    password_file = os.environ.get("CHAT_SOAK_PASSWORD_FILE")
    args.password = Path(password_file).read_text().strip() if password_file else os.environ["CHAT_SOAK_PASSWORD"]
    if args.action == "seed":
        users = args.count - args.extra_devices
        if users < 2 or users % 2 or args.group_size < 2 or args.group_size % 2 or not 0 <= args.extra_devices <= users:
            parser.error("account count and group size must be even and at least two; each extra device needs one account")
        return asyncio.run(seed(args))
    os.environ["CHAT_TEST_WIDGET_FILE_DIALOGS"] = "1"
    return asyncio.run(run(args))


if __name__ == "__main__":
    raise SystemExit(main())
