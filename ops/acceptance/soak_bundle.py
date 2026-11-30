"""Qt merged-forward slot with an independently planned Silo payload."""

import asyncio
import hashlib
import time

from soak_interactions import observe, text_digest, visit_latest
from soak_message_mutations import mutate_message


BUNDLE_SLOT = {"cycle": 5, "writer": 8, "peer": 10}
BUNDLE_GC_CYCLE = 8


def bundle_filename(seed):
    return f"bundle-{seed}.bin"


def bundle_plan(roster, seed):
    actors = {person["actor"]: person for person in roster}
    writer = actors[BUNDLE_SLOT["writer"]]
    peer = actors[BUNDLE_SLOT["peer"]]
    return {"writer": writer, "peer": peer, "source": writer["direct"], "target": writer["group"],
            "body": f"合并转发验证 {seed}", "name": bundle_filename(seed),
            "payload": hashlib.shake_256(f"bundle-payload-{seed}".encode()).digest(32768)}


def file_digest(payload):
    return hashlib.sha256(payload).hexdigest()


async def send_sources(ui, plan, root, deadline):
    body, filename = plan["body"], plan["name"]
    await ui.call("draft", text=body, markdown=False)
    if not (await ui.call("send"))["enabled"]:
        return None
    path = root / filename
    path.write_bytes(plan["payload"])
    await ui.call("queue_file", conv=plan["source"], path=str(path))
    sources = []

    async def published():
        state = await ui.call("soak_state")
        rows = [r for r in state["rows"] if r["id"] and r["sender"] == plan["writer"]["user"] and not r["deleted"]]
        text = next((r["id"] for r in rows if r["sha256"] == text_digest(body)), None)
        attachment = next((r["id"] for r in rows if r.get("attachment", {}).get("name") == filename), None)
        if text is not None and attachment is not None:
            sources[:] = [text, attachment]
        return bool(sources)

    return sources if await observe(published, deadline) else None


async def merge(ui, sources, target, deadline):
    try:
        await ui.call("multi", start=sources[0])
        result = await ui.call("multi", click=sources[1], modifier="ctrl")
        if set(result["selected"]) != set(sources) or set(result["valid"]) != set(sources):
            return False
        await ui.call("forward_picker", open=True)

        async def picker():
            current = await ui.call("forward_picker")
            return current.get("open") and current.get("methods")

        if not await observe(picker, deadline):
            return False
        if not (await ui.call("forward_picker", target=target, bundle=True)).get("confirmed", False):
            return False

        async def closed():
            return not (await ui.call("forward_picker")).get("open", False)

        return await observe(closed, deadline)
    finally:
        await ui.call("forward_picker", cancel=True)
        await ui.call("multi", key="esc")


async def own_bundle(ui, plan, deadline):
    bundle = None

    async def visible():
        nonlocal bundle
        view = await ui.call("soak_state")
        if view["conversation"] != plan["target"]:
            return False
        bundle = next((r for r in reversed(view["rows"]) if r["id"] and r["sender"] == plan["writer"]["user"]
                       and r["content"] == "bundle" and not r["deleted"]), None)
        return bundle is not None

    return bundle if await observe(visible, deadline) else None


async def write_bundle(ui, plan, root, record, start, deadline):
    record("bundle_intent", source=plan["source"], target=plan["target"], body_sha256=text_digest(plan["body"]),
           name=plan["name"], size=len(plan["payload"]), sha256=file_digest(plan["payload"]))
    sources = await send_sources(ui, plan, root, min(start + 33, deadline))
    if not sources or not await merge(ui, sources, plan["target"], deadline):
        return
    if not await visit_latest(ui, plan["target"], deadline):
        return
    row = await own_bundle(ui, plan, deadline)
    if row is None:
        return
    record("bundle_published", sources=sources, message=row["id"])
    if not await visit_latest(ui, plan["source"], deadline):
        return None
    if await mutate_message(ui, sources[1], "withdraw", deadline):
        async def withdrawn():
            return any(r["id"] == sources[1] and r["deleted"] for r in (await ui.call("soak_state"))["rows"])

        if await observe(withdrawn, deadline):
            record("bundle_source_withdrawn", message=sources[1])
            return row["id"]
    return None


async def read_bundle(ui, plan, root, record, download_after, deadline):
    if not await visit_latest(ui, plan["target"], deadline):
        return
    row = await own_bundle(ui, plan, deadline)
    if row is None:
        return
    await ui.call("bundle_view", open=row["id"])
    try:
        async def content():
            view = await ui.call("bundle_view")
            return view.get("count") == 2 and view.get("body") == plan["body"] and len(view.get("attachmentHeights", [])) == 1

        if not await observe(content, deadline):
            return
        await asyncio.sleep(max(0, download_after - time.monotonic()))
        record("bundle_peer_download_intent", message=row["id"])
        await ui.call("bundle_view", attachment_row=1)
        async def chooser():
            return (await ui.call("dialogstate")).get("chooser", False)

        if not await observe(chooser, deadline):
            return
        destination = root / "download" / plan["name"]
        await ui.call("dialogstate", destination=str(destination))

        async def saved():
            return destination.is_file()

        if await observe(saved, deadline):
            record("bundle_peer", message=row["id"], sha256=file_digest(destination.read_bytes()), size=destination.stat().st_size)
            return row["id"]
    finally:
        await ui.call("dialogstate", close=True)
        await ui.call("bundle_view", close=True)



async def bundle_slot(ui, plan, actor, root, record, start, interval):
    original_conversation = (await ui.call("soak_state"))["conversation"]
    deadline = start + interval * 0.88
    try:
        if actor == BUNDLE_SLOT["writer"] and original_conversation == plan["source"]:
            return await write_bundle(ui, plan, root, record, start, deadline)
        if actor == BUNDLE_SLOT["peer"]:
            return await read_bundle(ui, plan, root, record, start + interval * 0.67, deadline)
    finally:
        await visit_latest(ui, original_conversation, start + interval * 0.93)


async def bundle_gc_slot(ui, plan, actor, mid, record, deadline):
    if mid is None:
        return
    conversation = (await ui.call("soak_state"))["conversation"]
    try:
        if not await visit_latest(ui, plan["target"], deadline):
            return

        async def observed(deleted):
            state = await ui.call("soak_state")
            return state["conversation"] == plan["target"] and any(
                row["id"] == mid and row["sender"] == plan["writer"]["user"] and row["deleted"] == deleted
                for row in state["rows"])

        if actor == BUNDLE_SLOT["writer"]:
            if not await observe(lambda: observed(False), deadline):
                return
            record("bundle_gc_intent", message=mid)
            if not await mutate_message(ui, mid, "withdraw", deadline):
                return

        # The peer may enter the group after the update was already applied.
        # Use the ID it independently saw and downloaded in the earlier slot.
        if await observe(lambda: observed(True), deadline):
            record("bundle_gc_writer" if actor == BUNDLE_SLOT["writer"] else "bundle_gc_peer", message=mid)
    finally:
        await visit_latest(ui, conversation, deadline + 3)


def reconcile_bundle(conn, plan, evidence, observations=None):
    roles = {"bundle_intent": "writer", "bundle_published": "writer", "bundle_source_withdrawn": "writer",
             "bundle_peer_download_intent": "peer", "bundle_peer": "peer"}
    core_events = tuple(roles)
    if observations is not None:
        roles.update(bundle_gc_intent="writer", bundle_gc_writer="writer", bundle_gc_peer="peer")
    if set(evidence) != roles.keys() or any(evidence[key]["actor"] != plan[role]["actor"] for key, role in roles.items()):
        return set(), [["bundle", "missing_or_unexpected_evidence", sorted(evidence)]]
    intended, sent, withdrawn, requested, peer = (evidence[key] for key in core_events)
    payload = plan["payload"]
    expected = (plan["source"], plan["target"], text_digest(plan["body"]), plan["name"], len(payload), file_digest(payload))
    if tuple(intended.get(key) for key in ("source", "target", "body_sha256", "name", "size", "sha256")) != expected:
        return set(), [["bundle", "changed_intent"]]
    text, attachment = sent["sources"]
    bundle = sent["message"]
    if (withdrawn["message"], requested["message"], peer["message"], peer["size"], peer["sha256"]) != (
            attachment, bundle, bundle, len(payload), file_digest(payload)) or not withdrawn["utc"] < requested["utc"] <= peer["utc"]:
        return set(), [["bundle", "unexpected_peer_download_or_withdrawal"]]
    query = "SELECT sender_id, conversation_id, body, deleted, content FROM messages WHERE id=?"
    rows = [conn.execute(query, (mid,)).fetchone() for mid in (text, attachment, bundle)]
    writer = plan["writer"]["user"]
    deleted = observations is not None
    if not all(rows) or tuple(rows[0][:4]) != (writer, plan["source"], plan["body"], 0) or tuple(rows[1][:4]) != (
            writer, plan["source"], "", 1) or (rows[2][0], rows[2][1], rows[2][3], rows[2][4]) != (writer, plan["target"], int(deleted), "bundle"):
        return set(), [["bundle", "source_or_target_snapshot"]]
    items = list(conn.execute("""
        SELECT b.position,b.body,f.filename,f.size,f.checksum,
               (SELECT count(*) FROM message_attachments m WHERE m.object_key=b.object_key) AS live_sources
        FROM bundle_items b LEFT JOIN files f USING(object_key) WHERE b.parent=? ORDER BY b.position
        """, (bundle,)))
    if deleted:
        issue = check_bundle_gc(conn, plan, evidence, observations, bundle, items)
        return (set(), [issue]) if issue else ({text, attachment, bundle}, [])
    if len(items) != 2 or tuple(items[0][:3]) != (1, plan["body"], None) or tuple(items[1][2:]) != (
            plan["name"], len(payload), file_digest(payload), 0):
        return set(), [["bundle", "retained_reference_snapshot"]]
    return {text, attachment, bundle}, []


def check_bundle_gc(conn, plan, evidence, observations, bundle, items):
    mark = evidence["bundle_gc_intent"]["utc"]
    if items or any(evidence[key]["message"] != bundle or evidence[key]["utc"] < mark
                    for key in ("bundle_gc_intent", "bundle_gc_writer", "bundle_gc_peer")):
        return ["bundle", "last_reference_client_or_snapshot"]
    payload = plan["payload"]
    expected_file = [plan["name"], len(payload), file_digest(payload)]
    alive = [r for r in observations if evidence["bundle_source_withdrawn"]["utc"] <= r["utc"] < mark
             and r.get("file") == expected_file and r.get("counts") == {"direct": 0, "bundle": 1, "cleanup": 0}
             and r.get("head_status") == 200 and r.get("head_size") == len(payload)]
    if not alive or len({r["key"] for r in alive}) != 1:
        return ["bundle", "missing_live_silo_reference_evidence"]
    key = alive[0]["key"]
    collected = any(r.get("key") == key and r["utc"] >= mark and r.get("file") is None and
                    r.get("counts") == {"direct": 0, "bundle": 0, "cleanup": 0} and r.get("head_status") == 404 for r in observations)
    if not collected or conn.execute("SELECT 1 FROM files WHERE object_key=?", (key,)).fetchone():
        return ["bundle", "missing_periodic_silo_gc_evidence"]
    return None
