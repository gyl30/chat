"""Planned unread divider and navigation in a dedicated group conversation."""

from soak_interactions import observe, text_digest, visit_latest
from soak_sidebar import folder_matches, folder_slot

UNREAD_ROLES = {"writer": 18, "reader": 20}
UNREAD_CYCLES = {0: "prefix", 1: "acknowledge", 2: "unread", 3: "navigate", 4: "search_pages", 5: "folder"}
UNREAD_TITLE = "独立未读导航验收群"


def unread_plan(roster, seed):
    actors = {row["actor"]: row for row in roster}
    writer, reader = (actors[UNREAD_ROLES[role]] for role in ("writer", "reader"))
    if writer["unread_group"] != reader["unread_group"]:
        raise ValueError("unread roles must share their own room")
    return {"group": writer["unread_group"], "writer": writer, "reader": reader,
            "query": f"soakpages{seed}", "folder": reader["unread_folder"], "title": UNREAD_TITLE,
            "prefix": [f"已读准备 soakpages{seed} {i}" for i in range(24)],
            "unread": [f"新到消息 soakpages{seed} {i}" for i in range(28)]}


async def post_batch(ui, group, texts, record, phase, deadline):
    expected = list(map(text_digest, texts))
    record(f"unread_{phase}_intent", conversation=group, sha256=expected)
    for index, text in enumerate(texts):
        await ui.call("draft", text=text, markdown=False)

        async def enabled():
            state = await ui.call("state")
            return state["conv"] == group and state["draft"] == text and state["sendEnabled"]

        if not await observe(enabled, deadline) or not (await ui.call("send"))["enabled"]:
            record(f"unread_{phase}_driver_failure", conversation=group, sent=index)
            return

        async def accepted():
            state = await ui.call("state")
            return state["conv"] == group and not state["draft"]

        if not await observe(accepted, deadline):
            record(f"unread_{phase}_driver_failure", conversation=group, sent=index + 1)
            return
    ids = []

    async def published():
        state = await ui.call("soak_state")
        visible = {row["sha256"]: row["id"] for row in state["rows"] if row["id"] and not row["deleted"]}
        if state["conversation"] == group and all(sha in visible for sha in expected):
            ids[:] = [visible[sha] for sha in expected]
        return bool(ids)

    if await observe(published, deadline):
        record(f"unread_{phase}_published", conversation=group, ids=ids)


async def acknowledged(ui, group, last_text, record, phase, deadline):
    digest = text_digest(last_text)
    result = None

    async def matched():
        nonlocal result
        state = await ui.call("soak_state")
        if state["conversation"] != group:
            return False
        last = next((row["id"] for row in state["rows"] if row["id"] and not row["deleted"] and row["sha256"] == digest), None)
        if last and (await ui.call("reading"))["read"] >= last:
            result = last
            return True
        return False

    if await observe(matched, deadline):
        record(f"unread_{phase}", conversation=group, last=result)


async def navigate(ui, plan, record, deadline):
    group = plan["group"]
    if not (await ui.call("select", conv=group))["ok"]:
        return
    begin = text_digest(plan["unread"][0])
    boundary = None

    async def anchored():
        nonlocal boundary
        reading = await ui.call("reading")
        state = await ui.call("soak_state")
        boundary = next((r["id"] for r in state["rows"] if r["id"] and r["sha256"] == begin), None)
        return bool(boundary and reading["ready"] and reading["unread"] and reading["boundary"] == boundary)

    if not await observe(anchored, deadline):
        return
    await ui.call("reading", older=True)
    away = None

    async def before_jump():
        nonlocal away
        away = await ui.call("reading")
        return away["ready"] and away["unread"] and away["boundary"] == boundary and away["boundaryTop"] >= away["height"]

    if not await observe(before_jump, deadline):
        return
    # The divider marks where the view entered. The button uses the current
    # read frontier, which may already have advanced while that page was visible.
    visible = (await ui.call("soak_state"))["rows"]
    planned = set(map(text_digest, plan["unread"]))
    target = min((row["id"] for row in visible if row["id"] > away["read"] and row["sha256"] in planned), default=0)
    if not target:
        return
    record("unread_jump_intent", conversation=group, boundary=boundary, read=away["read"], target=target,
           top=away["boundaryTop"], height=away["height"])
    await ui.call("reading", unread=True)
    result = None

    async def after_jump():
        nonlocal result
        result = await ui.call("reading")
        return result["ready"] and result["boundary"] == target and 0 <= result["boundaryTop"] < result["height"] // 2

    if not await observe(after_jump, deadline):
        record("unread_jump_failed", conversation=group, boundary=boundary,
               observed={key: result[key] for key in ("boundary", "boundaryTop", "height", "topId", "last", "read", "unread")})
        return
    record("unread_jump_observed", conversation=group, boundary=result["boundary"], top=result["boundaryTop"], height=result["height"])
    if await visit_latest(ui, group, deadline):
        await acknowledged(ui, group, plan["unread"][-1], record, "final_read", deadline)


async def search_pages(ui, plan, record, deadline):
    group, query = plan["group"], plan["query"]
    record("unread_search_intent", conversation=group, sha256=text_digest(query))
    try:
        await ui.call("searchui", open=True)

        async def opened():
            return (await ui.call("searchui")).get("open")

        ids = []

        async def page(count, has_more):
            result = await ui.call("searchui")
            if result.get("selected_scope") == group and len(result.get("ids", [])) == count and result.get("more", False) == has_more:
                ids[:] = result["ids"]
                return True
            return False

        if not await observe(opened, deadline):
            return
        await ui.call("searchui", conversation=group, query=query)
        if await observe(lambda: page(50, True), deadline):
            record("unread_search_first", conversation=group, ids=ids.copy())
            await ui.call("searchui", more=True)
            if await observe(lambda: page(52, False), deadline):
                record("unread_search_complete", conversation=group, ids=ids.copy())
    finally:
        await ui.call("searchui", close=True)


async def unread_slot(ui, plan, phase, record, deadline):
    old = (await ui.call("soak_state"))["conversation"]
    group = plan["group"]
    try:
        if phase == "navigate":
            await navigate(ui, plan, record, deadline)
        elif phase == "search_pages":
            await search_pages(ui, plan, record, deadline)
        elif phase == "folder":
            await folder_slot(ui, plan, record, deadline)
        elif await visit_latest(ui, group, deadline):
            if phase == "acknowledge":
                await acknowledged(ui, group, plan["prefix"][-1], record, phase, deadline)
            else:
                await post_batch(ui, group, plan[phase], record, phase, deadline)
    finally:
        await visit_latest(ui, old, deadline + 3)


def reconcile_unread(conn, plan, evidence):
    roles = {"unread_prefix_intent": "writer", "unread_prefix_published": "writer", "unread_acknowledge": "reader",
             "unread_unread_intent": "writer", "unread_unread_published": "writer", "unread_jump_intent": "reader",
             "unread_jump_observed": "reader", "unread_final_read": "reader", "unread_search_intent": "reader",
             "unread_search_first": "reader", "unread_search_complete": "reader"}
    for action in ("move_intent", "moved", "collapsed", "search_visible", "restored"):
        roles[f"unread_folder_{action}"] = "reader"
    group = plan["group"]
    if set(evidence) != roles.keys() or any(evidence[key]["actor"] != plan[role]["actor"] or evidence[key]["conversation"] != group
                                           for key, role in roles.items()):
        return set(), [["unread_navigation", "missing_or_unexpected_evidence", sorted(evidence)]]
    ids, texts = [], []
    for key in ("prefix", "unread"):
        batch = plan[key]
        batch_ids = evidence[f"unread_{key}_published"]["ids"]
        if evidence[f"unread_{key}_intent"]["sha256"] != list(map(text_digest, batch)) or len(batch_ids) != len(batch):
            return set(), [["unread_navigation", "batch_mismatch", key]]
        ids.extend(batch_ids)
        texts.extend(batch)
    before, after = (evidence["unread_jump_" + stage] for stage in ("intent", "observed"))
    boundary = ids[len(plan["prefix"])]
    target = next((mid for mid in ids[len(plan["prefix"]):] if mid > before["read"]), 0)
    if (before["boundary"] != boundary or not target or before["target"] != target or after["boundary"] != target or before["top"] < before["height"] or
            not 0 <= after["top"] < after["height"] // 2 or evidence["unread_acknowledge"]["last"] != ids[len(plan["prefix"]) - 1]
            or evidence["unread_final_read"]["last"] != ids[-1]):
        return set(), [["unread_navigation", "natural_boundary_mismatch"]]
    order = ids[::-1]
    if (evidence["unread_search_intent"]["sha256"] != text_digest(plan["query"]) or
            evidence["unread_search_first"]["ids"] != order[:50] or evidence["unread_search_complete"]["ids"] != order):
        return set(), [["search_pagination", "natural_result_order_mismatch", {"expected": order,
                         "first": evidence["unread_search_first"]["ids"], "complete": evidence["unread_search_complete"]["ids"]}]]
    actual = [tuple(row) for row in conn.execute("SELECT id,sender_id,body,deleted FROM messages WHERE conversation_id=? ORDER BY id", (group,))]
    expected = [(mid, plan["writer"]["user"], text, 0) for mid, text in zip(ids, texts)]
    row = conn.execute("SELECT last_read_message_id FROM conversation_members WHERE conversation_id=? AND user_id=?", (group, plan["reader"]["user"])).fetchone()
    if actual != expected or not row or row[0] != ids[-1]:
        return set(), [["unread_navigation", "snapshot_mismatch"]]
    if not folder_matches(conn, plan, evidence):
        return set(), [["conversation_folder", "membership_or_observation_differs"]]
    return set(ids), []
