import asyncio
import hashlib
import time

from soak_interactions import observe


TRANSFER_ACTOR = 10
TRANSFER_CYCLES = {7: "resume", 9: "download", 10: "cancel"}
TRANSFER_DOWNLOAD_CYCLE = next(cycle for cycle, action in TRANSFER_CYCLES.items() if action == "download")
DOWNLOAD_RETRY_SECONDS = 180


def payload(seed, purpose):
    return hashlib.shake_256(f"transfer-{seed}-{purpose}".encode()).digest(2 * 1024**2)


def filename(seed, purpose):
    return f"transfer-{seed}-{purpose}.bin"


def checksum(data):
    return hashlib.sha256(data).hexdigest()


async def select_upload_conversation(ui, conversation, deadline):
    async def selectable():
        return (await ui.call("soak_state"))["conversation"] == conversation or (await ui.call("select", conv=conversation))["ok"]

    return await observe(selectable, deadline)


async def resume_disconnected_attachment(ui, filename, *, after_fault=False):
    suffix = f" · {filename} · 连接已断开，上传已暂停"
    state = await ui.call("transfers")
    labels = [label for label in state["resumable"]
              if label.endswith(suffix) or (after_fault and f" · {filename} · " in label)]
    if len(labels) != 1:
        return False
    return (await ui.call("transfers", label=labels[0], action="继续上传")).get("triggered", False)


async def retry_interrupted_download(ui, destination):
    tasks = (await ui.call("downloads"))["rows"]
    index = next((i for i, task in enumerate(tasks) if task["path"] == str(destination)
                  and task["status"].startswith("失败")), None)
    return index is not None and (await ui.call("downloads", row=index, action="重试")).get("triggered", False)


async def continue_interrupted_attachment(ui, item, connection, restored):
    after_fault = restored > item.get("resumed_after", 0)
    reconnected = connection > item["resume_connection"]
    if not await resume_disconnected_attachment(ui, item["path"].name, after_fault=after_fault or reconnected):
        return False
    item["resumed_after"] = max(restored, item.get("resumed_after", 0))
    item["resume_connection"] = connection
    return True


async def own_attachment_receipt(ui, model, user, conversation, filename):
    if model["conversation"] == conversation:
        if row := next((row for row in model["rows"] if row["id"] and row["sender"] == user and
                       row.get("attachment", {}).get("name") == filename), None):
            return row
    return (await ui.call("attachment_receipt", filename=filename)).get("row")


async def save_observed_attachment(ui, conversation, message, destination):
    await ui.call("preview", conv=conversation, id=message, filename=destination.name, inline=False)
    await ui.wait("dialogstate", lambda info: info["shown"])
    await ui.call("dialogstate", save=True, destination=str(destination))
    await ui.call("dialogstate", close=True)


async def upload_slot(ui, root, journal, person, seed, purpose, record, deadline, restart=None):
    data = payload(seed, purpose)
    path = root / filename(seed, purpose)
    path.write_bytes(data)
    sha = checksum(data)
    conversation = person["group"]
    record("transfer_upload_intent", purpose=purpose, conversation=conversation, sha256=sha, size=len(data), name=path.name)
    await ui.call("queue_file", conv=conversation, path=str(path))
    task = None
    label = None

    async def active():
        nonlocal task, label
        task = next((t for t in journal()["tasks"] if t["checksum"] == sha), None)
        labels = (await ui.call("transfers"))["labels"]
        label = next((entry for entry in labels if f" · {path.name} · " in entry), None)
        return task is not None and label is not None

    if not await observe(active, deadline):
        return None
    client = task["client"]
    if purpose == "cancel":
        await asyncio.sleep(1)
        if not await active() or task["client"] != client or not (await ui.call("transfers", label=label, action="取消上传")).get("triggered"):
            return None

        async def cancelled():
            return not any(t["client"] == client for t in journal()["tasks"])

        if await observe(cancelled, deadline):
            record("transfer_upload_cancelled", client=client, sha256=sha)
        return None

    await asyncio.sleep(1)
    if not await active() or not (await ui.call("transfers", label=label, action="暂停上传")).get("triggered"):
        return None

    async def paused():
        return await active() and label in (await ui.call("transfers"))["resumable"]

    if not await observe(paused, deadline) or task["client"] != client:
        return None
    first = task["confirmed"]
    await asyncio.sleep(2)
    if not await paused() or task["client"] != client or task["confirmed"] != first:
        return None
    state = await ui.call("soak_state")
    if any(row["id"] > 0 and row.get("attachment", {}).get("name") == path.name for row in state["rows"]):
        record("transfer_premature_publication", client=client)
        return None
    record("transfer_upload_paused", client=client, confirmed=first, sha256=sha)
    installation = journal()["installation"]
    if restart:
        previous_pid = ui.proc.pid
        record("transfer_restart_intent", client=client, pid=previous_pid, installation=installation, confirmed=first)
        await restart()
        if (not await observe(active, deadline) or task["client"] != client or task["confirmed"] < first or
                journal()["installation"] != installation or ui.proc.pid == previous_pid):
            return None
        record("transfer_restart_observed", client=client, pid=ui.proc.pid, installation=installation, confirmed=task["confirmed"])
    if not restart or label in (await ui.call("transfers"))["resumable"]:
        if not (await ui.call("transfers", label=label, action="继续上传")).get("triggered"):
            return None
    record("transfer_upload_continued", client=client)
    return client


async def observe_upload_publication(ui, journal, conversation, seed, client, record):
    state = await ui.call("soak_state")
    if state["conversation"] != conversation or any(t["client"] == client for t in journal()["tasks"]):
        return None
    name = filename(seed, "resume")
    message = next((row["id"] for row in state["rows"] if row["id"] and row["conversation"] == conversation
                    and row["client_id"] == client and row.get("attachment", {}).get("name") == name), None)
    if message is None:
        return None
    record("transfer_upload_published", client=client, message=message)
    return message


async def download_slot(ui, root, conversation, message, seed, record, deadline):
    name = filename(seed, "resume")
    destination = root / "download" / name

    async def save():
        await ui.call("preview", conv=conversation, id=message, filename=name, inline=False)

        async def opened():
            return (await ui.call("dialogstate")).get("shown")

        if not await observe(opened, deadline):
            return False
        await ui.call("dialogstate", save=True, destination=str(destination))
        await ui.call("dialogstate", close=True)
        return True

    def parts():
        return list(destination.parent.glob(f"{destination.name}.part-*"))

    async def partial():
        try:
            return any(part.stat().st_size > 0 for part in parts())
        except FileNotFoundError:
            return False

    record("transfer_download_intent", message=message)
    if not await save() or not await observe(partial, deadline):
        return
    rows = (await ui.call("downloads"))["rows"]
    index = next((i for i, row in enumerate(rows) if row["path"] == str(destination) and row["status"] == "下载中"), None)
    if index is None or not (await ui.call("downloads", row=index, action="取消")).get("triggered"):
        return
    cancelled_id = rows[index]["id"]

    async def cleaned():
        rows = (await ui.call("downloads"))["rows"]
        return not destination.exists() and not parts() and any(r["id"] == cancelled_id and r["status"] == "已取消" for r in rows)

    if not await observe(cleaned, deadline):
        return
    record("transfer_download_cancelled", message=message, task=cancelled_id)
    mark = time.monotonic()
    record("transfer_download_retry_intent", message=message, budget_seconds=DOWNLOAD_RETRY_SECONDS)
    if await save():
        return destination, cancelled_id, message, mark + DOWNLOAD_RETRY_SECONDS
    return None


async def observe_retried_download(ui, pending, record):
    destination, cancelled_id, message, deadline = pending
    if time.monotonic() > deadline:
        record("transfer_download_timeout", message=message)
        return None
    rows = (await ui.call("downloads"))["rows"]
    done = next((row for row in rows if row["id"] != cancelled_id and row["path"] == str(destination) and row["status"] == "已完成"), None)
    if done and destination.is_file() and not any(destination.parent.glob(f"{destination.name}.part-*")):
        record("transfer_download_retried", message=message, task=done["id"], sha256=checksum(destination.read_bytes()), size=destination.stat().st_size)
        return None
    return pending


def reconcile_transfer(conn, person, seed, evidence, restart=False, history=False):
    expected_events = {"transfer_upload_intent:resume", "transfer_upload_intent:cancel", "transfer_upload_cancelled",
                       "transfer_upload_paused", "transfer_upload_continued", "transfer_upload_published",
                       "transfer_download_intent", "transfer_download_cancelled", "transfer_download_retry_intent", "transfer_download_retried"}
    history_events = {"transfer_history_" + phase for phase in ("search_intent", "error", "retried", "empty")}
    if history:
        expected_events |= history_events
    if restart:
        expected_events.update(("transfer_restart_intent", "transfer_restart_observed"))
    if set(evidence) != expected_events or any(item["actor"] != TRANSFER_ACTOR for item in evidence.values()):
        return None, [["transfer", "missing_or_unexpected_evidence", sorted(evidence)]]
    group = person["group"]
    for purpose in ("resume", "cancel"):
        intent = evidence["transfer_upload_intent:" + purpose]
        data = payload(seed, purpose)
        if tuple(intent[key] for key in ("conversation", "sha256", "size", "name")) != (group, checksum(data), len(data), filename(seed, purpose)):
            return None, [["transfer", "changed_independent_intent", purpose]]
    paused, continued, published = (evidence["transfer_upload_" + key] for key in ("paused", "continued", "published"))
    client, message = published["client"], published["message"]
    if not (paused["client"] == continued["client"] == client and paused["confirmed"] == 0 and paused["sha256"] == checksum(payload(seed, "resume"))):
        return None, [["transfer", "resumed_task_identity"]]
    if restart:
        before, after = (evidence["transfer_restart_" + key] for key in ("intent", "observed"))
        if (before["client"] != client or after["client"] != client or before["pid"] == after["pid"] or
                not before["installation"] or before["installation"] != after["installation"] or
                before["confirmed"] != paused["confirmed"] or after["confirmed"] < before["confirmed"] or
                not paused["monotonic"] < before["monotonic"] < after["monotonic"] < continued["monotonic"] < published["monotonic"]):
            return None, [["transfer", "restarted_task_identity"]]
    cancel = evidence["transfer_upload_cancelled"]
    if cancel["client"] == client or cancel["sha256"] != checksum(payload(seed, "cancel")):
        return None, [["transfer", "cancelled_task_identity"]]
    if conn.execute("SELECT 1 FROM messages WHERE sender_id=? AND client_id=?", (person["user"], cancel["client"])).fetchone() or conn.execute(
            "SELECT 1 FROM files WHERE filename=?", (filename(seed, "cancel"),)).fetchone() or conn.execute(
            "SELECT 1 FROM attachment_uploads WHERE user_id=? AND client_id=?", (person["user"], cancel["client"])).fetchone():
        return None, [["transfer", "cancelled_upload_published"]]
    row = conn.execute("""
        SELECT m.sender_id,m.client_id,m.conversation_id,m.deleted,f.filename,f.size,f.checksum
        FROM messages m JOIN message_attachments a ON a.message_id=m.id JOIN files f USING(object_key) WHERE m.id=?
        """, (message,)).fetchone()
    expected_data = payload(seed, "resume")
    if not row or tuple(row) != (person["user"], client, group, 0, filename(seed, "resume"), len(expected_data), checksum(expected_data)):
        return None, [["transfer", "published_upload_snapshot"]]
    if (any(evidence["transfer_download_" + key]["message"] != message for key in ("intent", "cancelled", "retry_intent", "retried"))
            or published["monotonic"] > evidence["transfer_download_intent"]["monotonic"]):
        return None, [["transfer", "download_message_identity"]]
    if history:
        timeline = [evidence["transfer_history_" + key]["monotonic"] for key in ("search_intent", "error", "retried", "empty")]
        if (any((evidence[event]["conversation"], evidence[event]["message"]) != (group, message) for event in history_events) or
                evidence["transfer_history_search_intent"]["query_sha256"] != checksum(filename(seed, "resume").encode()) or
                evidence["transfer_history_error"]["injected_replies"] != 1 or
                not all(a < b for a, b in zip(timeline, timeline[1:]))):
            return None, [["transfer", "invalid_shared_file_search_evidence"]]
    done = evidence["transfer_download_retried"]
    retry = evidence["transfer_download_retry_intent"]
    if (done["task"] == evidence["transfer_download_cancelled"]["task"] or (done["size"], done["sha256"]) != (len(expected_data), checksum(expected_data))
            or retry.get("budget_seconds") != DOWNLOAD_RETRY_SECONDS or not 0 <= done["monotonic"] - retry["monotonic"] <= DOWNLOAD_RETRY_SECONDS):
        return None, [["transfer", "retried_download_digest"]]
    return message, []
