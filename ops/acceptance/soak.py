"""Run sustained message operations through the Qt acceptance probe."""

import argparse
import asyncio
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


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write_record(log, event, **fields):
    log.write(json.dumps(dict(event=event, utc=time.time(), **fields)) + "\n")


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
        for rpc in clients:
            await rpc.ok("logout_session")
    for person in actors[:args.extra_devices]:
        actors.append(dict(person, actor=len(actors)))
    args.roster.write_text(json.dumps(actors, indent=2) + "\n")


async def at(utc):
    await asyncio.sleep(max(0, utc - time.time()))


async def wait_for_load(utc, stop):
    if not stop.is_set():
        try:
            await asyncio.wait_for(stop.wait(), timeout=max(0, utc - time.time()))
        except asyncio.TimeoutError:
            pass
    return not stop.is_set()


async def wait_row(ui, accept, deadline):
    while time.time() < deadline:
        model = await ui.call("soak_state")
        if row := next((row for row in model["rows"] if row["id"] and accept(row)), None):
            return row
        await asyncio.sleep(0.4)
    return None


async def use_client(args, person, stop):
    actor = person["actor"]
    root = args.output / f"actor{actor:03}"
    for directory in ("data", "config", "cache", "state", "download"):
        (root / directory).mkdir(parents=True, exist_ok=True)
    ui = Desktop()
    rng = random.Random(args.seed + actor)
    with ((root / "events.jsonl").open("a", buffering=1) as log,
          (root / "fixtures.jsonl").open("a", buffering=1) as fixtures,
          (root / "client.log").open("ab", buffering=0) as stderr):
        data = dict(actor=actor, user=person["user"], host=args.host)
        try:
            await ui.start(
                args.probe, root, args.url, person["name"], person["user"], args.password,
                native=args.platform != "offscreen", platform=args.platform, stderr=stderr,
            )
            if time.time() > args.start:
                raise RuntimeError(f"actor {actor} missed the scheduled ready time")
            write_record(log, "ready", **data, pid=ui.proc.pid, platform=args.platform)
            previous_rows = {}
            for number in range(args.cycles):
                start = args.start + number * args.interval
                if not await wait_for_load(start + rng.uniform(0, args.interval * 0.12), stop):
                    break
                conversation = person["group" if number % 3 != 2 else "direct"]
                if (await ui.call("soak_state"))["conversation"] != conversation:
                    await ui.wait("select", lambda state: state["ok"], conv=conversation)
                    previous_rows.clear()
                operation = f"{args.seed}-{actor}-{number}"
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

                write_record(log, "intent", **data, operation=operation, conversation=conversation,
                             kind="attachment" if file else "text", expected=expected)
                os.fsync(log.fileno())
                if file:
                    await ui.call("queue_file", conv=conversation, path=str(file))
                else:
                    await ui.call("draft", text=original, markdown=markdown)
                    result = await ui.call("send")
                    if not result["enabled"]:
                        write_record(log, "send_disabled", **data, operation=operation)

                def matches(row):
                    return row["sender"] == person["user"] and (
                        row.get("attachment", {}).get("name") == file.name if file
                        else row["sha256"] == expected["sha256"]
                    )

                row = await wait_row(ui, matches, start + args.interval * 0.67)
                write_record(log, "settled" if row else "pending", **data,
                             operation=operation, row=row)
                if file and row:
                    destination = root / "download" / file.name
                    await ui.call("preview", conv=conversation, id=row["id"], filename=file.name,
                                  inline=False)
                    await ui.wait("dialogstate", lambda info: info["shown"])
                    await ui.call("dialogstate", save=True, destination=str(destination))
                    end = start + args.interval * 0.87
                    while not destination.exists() and time.time() < end:
                        await asyncio.sleep(0.4)
                    write_record(log, "download", **data, operation=operation,
                                 sha256=digest(destination.read_bytes()) if destination.exists() else None)
                    await ui.call("dialogstate", close=True)

                if row and not file and (number + actor) % 11 == 7 and time.time() < start + args.interval * 0.73:
                    write_record(log, "search_intent", **data, operation=operation,
                                 conversation=conversation, message_id=row["id"])
                    await ui.call("history", conv=conversation, open=True)
                    await ui.wait("history", lambda dialog: dialog["open"])
                    dialog = await ui.call("history", query=operation)
                    while time.time() < start + args.interval * 0.88:
                        dialog = await ui.call("history")
                        if any(hit["id"] == row["id"] for hit in dialog["rows"]):
                            write_record(log, "search_match", **data, operation=operation, message_id=row["id"])
                            break
                        await asyncio.sleep(0.4)
                    else:
                        write_record(log, "search_unconfirmed", **data, operation=operation, status=dialog["status"])
                    await ui.call("history", close=True)

                await at(start + args.interval * 0.90)
                model = await ui.call("soak_state")
                rows = model.pop("rows")
                changed = [row for row in rows if not row["id"] or previous_rows.get(row["id"]) != row]
                previous_rows = {row["id"]: row for row in rows if row["id"]}
                write_record(log, "model", **data, model=model, rows=changed)
                if not stop.is_set() and args.platform == "offscreen" and args.host.endswith("-A") and actor % 12 == 0 and number % 41 == 7:
                    installation = journal_state(root)["installation"]
                    previous = ui.proc.pid
                    await ui.call("quit")
                    if await asyncio.wait_for(ui.proc.wait(), timeout=10):
                        raise RuntimeError(f"actor {actor} failed to exit cleanly for device restart")
                    await ui.start(args.probe, root, args.url, person["name"], person["user"],
                                   "", platform=args.platform, stderr=stderr)
                    if installation != journal_state(root)["installation"]:
                        raise RuntimeError(f"actor {actor} changed installation during restart")
                    write_record(log, "restart", **data, previous_pid=previous, pid=ui.proc.pid)
                    previous_rows.clear()
            await wait_for_load(args.start + args.interval * args.cycles, stop)
            write_record(log, "end_of_load", **data, interrupted=stop.is_set(), model=await ui.call("soak_state"))
            await asyncio.sleep(args.settle)
            final = await ui.call("soak_state")
            write_record(log, "final_model", **data, model=final)
            write_record(log, "final_journal", **data, **journal_state(root))
            await ui.call("quit")
            exit_code = await asyncio.wait_for(ui.proc.wait(), timeout=10)
            write_record(log, "exit", **data, code=exit_code)
            if exit_code:
                raise RuntimeError(f"Qt actor {actor} exited with {exit_code}")
        finally:
            if hasattr(ui, "proc"):
                await ui.stop()


async def run(args):
    actors = json.loads(args.roster.read_text())
    selected = set(args.actors)
    actors = [actor for actor in actors if actor["actor"] in selected]
    if len(actors) != len(selected):
        raise ValueError("missing actor configuration")
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    loop.add_signal_handler(signal.SIGUSR1, stop.set)
    # A failing process must not stop recording the remaining actors.
    try:
        results = await asyncio.gather(*(use_client(args, actor, stop) for actor in actors), return_exceptions=True)
    finally:
        loop.remove_signal_handler(signal.SIGUSR1)
    failures = [result for result in results if result is not None]
    for failure in failures:
        print(type(failure).__name__, str(failure), flush=True)
    return int(bool(failures))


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
    model = {}
    presence = {person["actor"]: dict(intents=0, reads=0) for person in roster}
    installations = {}
    residual = {}
    for path in args.logs.rglob("events.jsonl"):
        for line in path.open():
            entry = json.loads(line)
            event = entry["event"]
            if event == "intent":
                key = entry["operation"]
                if key in intents:
                    raise ValueError(f"duplicate independent intent: {key}")
                intents[key] = entry
                presence[entry["actor"]]["intents"] += 1
            elif event == "settled":
                results[entry["operation"]] = entry["row"]
            elif event == "download":
                downloads[entry["operation"]] = entry["sha256"]
            elif event == "model":
                presence[entry["actor"]]["reads"] += 1
                for row in entry["rows"]:
                    if row["id"]:
                        model[entry["actor"], row["id"]] = row
            elif event in ("end_of_load", "final_model"):
                for row in entry["model"]["rows"]:
                    if row["id"]:
                        model[entry["actor"], row["id"]] = row
            elif event == "final_journal":
                if installation := entry.get("installation"):
                    installations[entry["actor"]] = installation
                residual[entry["actor"]] = {field: len(entry[field]) for field in ("outbox", "tasks", "drafts")}

    query = """
        SELECT m.id,m.client_id,m.sender_id,m.conversation_id,m.body,m.archive_key,
               m.markdown,m.reply_to_id,f.filename,f.size,f.checksum
        FROM messages m
        LEFT JOIN message_attachments a ON a.message_id=m.id
        LEFT JOIN files f ON f.object_key=a.object_key
        WHERE m.conversation_id=? AND m.sender_id=? AND NOT m.deleted
    """
    matched_ids = set()
    issues = []
    if args.cycles:
        for actor, counts in presence.items():
            if any(count != args.cycles for count in counts.values()):
                issues.append(["actor", actor, "missing_activity", counts])
            if actor not in installations or any(residual.get(actor, {}).values()):
                issues.append(["actor", actor, "unexpected_or_missing_journal", residual.get(actor)])
        if len(set(installations.values())) != len(roster):
            issues.append(["installation_count", len(set(installations.values())), len(roster)])
    for key, item in intents.items():
        conversation, user = item["conversation"], item["user"]
        expected = item["expected"]
        file = item["kind"] == "attachment"
        candidates = conn.execute(query, (conversation, user)).fetchall()
        true_rows = [row for row in candidates if (
            row["filename"] == expected["name"] if file
            else digest(body(row).encode()) == expected["sha256"]
        )]
        if len(true_rows) != 1:
            issues.append([key, "server_count", len(true_rows)])
            continue
        stored = true_rows[0]
        matched_ids.add(stored["id"])
        ack = results.get(key)
        owner = model.get((item["actor"], stored["id"]))
        if not ack and not owner:
            issues.append([key, "missing_from_sending_qt_model"])
        elif (ack or owner)["client_id"] != stored["client_id"] or (ack or owner)["id"] != stored["id"]:
            issues.append([key, "sender_identifiers_differ"])
        if not file and (bool(stored["markdown"]) != expected.get("markdown", False)
                         or (stored["reply_to_id"] or 0) != expected.get("reply", 0)):
            issues.append([key, "server_text_metadata"])
        if file and (
            stored["size"] != expected["size"] or stored["checksum"] != expected["sha256"]
            or downloads.get(key) != expected["sha256"]
        ):
            issues.append([key, "attachment_digest_or_size"])
        for peer in roster:
            if peer["actor"] != item["actor"] and conversation in (peer["direct"], peer["group"]):
                observed = model.get((peer["actor"], stored["id"]))
                if not observed or observed["sender"] != user or (
                    observed.get("attachment", {}).get("name") != expected["name"] if file
                    else (observed["sha256"] != expected["sha256"]
                          or observed["markdown"] != expected.get("markdown", False)
                          or observed["reply"] != expected.get("reply", 0))
                ):
                    issues.append([key, "peer_model", peer["actor"]])
    unaccounted = [row["id"] for row in conn.execute("SELECT id FROM messages") if row["id"] not in matched_ids]
    if unaccounted:
        issues.append(["unplanned_messages", unaccounted])
    print(json.dumps(dict(intents=len(intents), committed=len(matched_ids), activity=presence, issues=issues), indent=2))
    return int(not intents or bool(issues))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    setup = commands.add_parser("seed")
    setup.add_argument("url")
    setup.add_argument("roster", type=Path)
    setup.add_argument("count", type=int)
    setup.add_argument("--group-size", type=int, default=4)
    setup.add_argument("--extra-devices", type=int, default=0)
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
    load.add_argument("--seed", type=int, required=True)
    load.add_argument("--settle", type=int, default=0, help="seconds after load stops before exporting settled state")
    load.add_argument("--files", action="store_true")
    check = commands.add_parser("reconcile")
    check.add_argument("logs", type=Path)
    check.add_argument("roster", type=Path)
    check.add_argument("snapshot", type=Path)
    check.add_argument("--cycles", type=int)
    args = parser.parse_args()
    if args.action == "reconcile":
        return reconcile(args)
    args.password = os.environ["CHAT_SOAK_PASSWORD"]
    if args.action == "seed":
        users = args.count - args.extra_devices
        if users < 2 or users % 2 or args.group_size < 2 or args.group_size % 2 or not 0 <= args.extra_devices <= users:
            parser.error("account count and group size must be even and at least two; each extra device needs one account")
        return asyncio.run(seed(args))
    # The native window still uses its actual Wayland or X11 platform. Only the
    # scripted chooser needs Qt widgets with a controllable destination field.
    os.environ["CHAT_TEST_WIDGET_FILE_DIALOGS"] = "1"
    return asyncio.run(run(args))


if __name__ == "__main__":
    raise SystemExit(main())
