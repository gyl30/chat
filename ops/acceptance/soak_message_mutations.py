"""Stable-message-ID Qt operations for the mutation workload."""

import asyncio
import time

from soak_interactions import observe, text_digest


MUTATION_ROLES = {"writer": 8, "peer": 10}
MUTATION_CYCLES = {3: "edit", 12: "withdraw"}


async def mutate_message(ui, message, action, deadline, *, text=None):
    label = {"edit": "编辑", "withdraw": "撤回消息"}[action]
    await ui.call("message_menu", open=message)

    async def has_action():
        return label in (await ui.call("message_menu")).get("actions", ())

    if not await observe(has_action, deadline):
        return False
    await ui.call("message_menu", action=label)
    dialog = "edit_message_dialog" if action == "edit" else "confirm"

    async def active():
        options = {"accept": False} if action == "withdraw" else {}
        return (await ui.call(dialog, **options)).get("open")

    if not await observe(active, deadline):
        return False
    result = await ui.call(dialog, **({"text": text} if action == "edit" else {"accept": True}))
    return bool(result.get("submitted" if action == "edit" else "open"))


def mutation_intent(seed, cycle, writer):
    action = MUTATION_CYCLES[cycle]
    operation = f"mutation-{seed}-{cycle}"
    original = f"变更源 {operation} 🧪"
    updated = f"编辑完成 {operation} ✅" if action == "edit" else ""
    return dict(operation=operation, action=action, conversation=writer["group"], original=original, updated=updated)


async def mutation_slot(ui, intent, user, writing, record, start, interval):
    original = text_digest(intent["original"])
    target = text_digest(intent["updated"])
    action = intent["action"]
    conversation = intent["conversation"]
    cutoff, deadline = start + interval * 0.61, start + interval * 0.88
    fields = dict(operation=intent["operation"], action=action, conversation=conversation)
    if writing:
        record("mutation_intent", **fields, original=original, updated=target)
        await ui.call("draft", text=intent["original"], markdown=False)
        if not (await ui.call("send"))["enabled"]:
            return
    message = 0

    async def visible_original():
        nonlocal message
        state = await ui.call("soak_state")
        if state["conversation"] != conversation:
            return False
        message = next((row["id"] for row in state["rows"] if row["id"] and row["sender"] == user
                        and not row["deleted"] and row["sha256"] == original), 0)
        return bool(message)

    if not await observe(visible_original, cutoff):
        return
    record("mutation_local_source" if writing else "mutation_peer_source", **fields, message=message, sha256=original)
    if writing:
        await asyncio.sleep(max(0, cutoff - time.monotonic()))
        if not await mutate_message(ui, message, action, deadline, text=intent["updated"]):
            return
    result = {}

    async def changed():
        state = await ui.call("soak_state")
        if state["conversation"] != conversation:
            return False
        row = next((row for row in state["rows"] if row["id"] == message and row["sender"] == user), None)
        if row and (row["deleted"] if action == "withdraw" else not row["deleted"] and row["sha256"] == target):
            result.update(sha256=row["sha256"], deleted=row["deleted"])
            return True
        return False

    ok = await observe(changed, deadline)
    record("mutation_local_result" if writing else "mutation_peer_result", **fields, message=message, ok=ok, **result)


def reconcile_mutations(conn, seed, roster, evidence):
    actors = {row["actor"]: row for row in roster}
    writer, peer = (actors[MUTATION_ROLES[key]] for key in ("writer", "peer"))
    valid_ids, issues = {}, []
    expected_events = {f"mutation_{role}_{phase}": actor["actor"]
                       for role, actor in (("local", writer), ("peer", peer)) for phase in ("source", "result")}
    expected_events["mutation_intent"] = writer["actor"]
    for cycle, action in MUTATION_CYCLES.items():
        expected = mutation_intent(seed, cycle, writer)
        op = expected["operation"]
        records = evidence.get(op, {})
        if (set(records) != set(expected_events) or any(records[key].get("actor") != actor or
                records[key].get("action") != action or records[key].get("conversation") != writer["group"]
                for key, actor in expected_events.items())):
            issues.append([op, "mutation_evidence", sorted(records)])
            continue
        original = text_digest(expected["original"])
        target = text_digest(expected["updated"])
        intent = records["mutation_intent"]
        message = records["mutation_local_source"]["message"]
        if (intent.get("original"), intent.get("updated")) != (original, target) or any(
                record.get("message") != message or (record.get("sha256") != original if key.endswith("source") else
                not record.get("ok") or record.get("deleted") != (action == "withdraw") or
                (action == "edit" and record.get("sha256") != target))
                for key, record in records.items() if key != "mutation_intent"):
            issues.append([op, "mutation_model_or_intent"])
            continue
        row = conn.execute("SELECT sender_id,conversation_id,body,deleted,edited_at FROM messages WHERE id=?", (message,)).fetchone()
        if (not row or tuple(row[:4]) != (writer["user"], writer["group"], expected["updated"], int(action == "withdraw")) or
                (action == "edit" and not row[4])):
            issues.append([op, "mutation_database"])
            continue
        valid_ids[action] = message
    if unplanned := evidence.keys() - {mutation_intent(seed, cycle, writer)["operation"] for cycle in MUTATION_CYCLES}:
        issues.append(["unplanned_mutations", sorted(unplanned)])
    return valid_ids, issues
