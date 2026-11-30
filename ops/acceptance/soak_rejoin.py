"""Two real Qt roles leave and rejoin an isolated invited group."""

from soak_group_lifecycle import GROUP_ROLES, message_id, send
from soak_interactions import observe, text_digest, visit_latest

REJOIN_TITLE = "独立退群重入验收群"
REJOIN_CYCLES = {7: "leave", 8: "join"}


def rejoin_plan(roster, seed):
    actors = {item["actor"]: item for item in roster}
    owner, member = (actors[GROUP_ROLES[role]] for role in ("owner", "member"))
    if owner["rejoin_group"] != member["rejoin_group"]:
        raise ValueError("rejoin roles must share the same isolated test group")
    return {"owner": owner, "member": member, "group": owner["rejoin_group"],
            "before": f"退群前 {seed}", "absent": f"离开期间 {seed}", "after": f"归来后 {seed}"}


async def membership_visible(ui, plan, joined, deadline):
    await ui.call("group", id=plan["group"])
    try:
        async def current():
            result = await ui.call("moderate", members=True)
            ids = {item["id"] for item in result.get("list", [])}
            return result.get("open") and plan["owner"]["user"] in ids and (plan["member"]["user"] in ids) == joined

        return await observe(current, deadline)
    finally:
        await ui.call("moderate", close=True)


async def post(ui, plan, phase, record, deadline):
    record(f"rejoin_{phase}_intent", conversation=plan["group"], sha256=text_digest(plan[phase]))
    if await send(ui, plan[phase]) and (mid := await message_id(ui, plan[phase], deadline)):
        record(f"rejoin_{phase}_published", conversation=plan["group"], message=mid)
        return mid
    return None


async def leave(ui, plan, record, deadline):
    if not (before := await message_id(ui, plan["before"], deadline)):
        return
    group = plan["group"]
    record("rejoin_leave_intent", conversation=group, before=before)
    await ui.call("group", id=group)
    if not await observe(lambda: button(ui, "canLeave"), deadline):
        return
    await ui.call("group_membership", leave=True)

    async def confirmation():
        return (await ui.call("confirm", accept=False))["open"]

    if not await observe(confirmation, deadline):
        return
    await ui.call("confirm", accept=True)

    async def absent():
        return not (await ui.call("select", conv=group))["ok"]

    if await observe(absent, deadline):
        record("rejoin_member_absent", conversation=group, before=before)


async def button(ui, key):
    return (await ui.call("group_membership"))[key]


async def join(ui, plan, invite, record, deadline):
    group = plan["group"]
    record("rejoin_join_intent", conversation=group)
    await ui.call("group_membership", openJoin=True)
    if not await observe(lambda: button(ui, "joinOpen"), deadline):
        return
    if not (await ui.call("group_membership", invite=invite)).get("joinSubmitted"):
        return

    async def available():
        return (await ui.call("select", conv=group))["ok"]

    if not await observe(available, deadline) or not await visit_latest(ui, group, deadline):
        return
    after = await message_id(ui, plan["after"], deadline)
    if after is None:
        return
    state = await ui.call("soak_state")
    if state["conversation"] == group and [row["id"] for row in state["rows"] if row["id"]] == [after]:
        record("rejoin_member_scope", conversation=group, floor=state["floor"], message=after)


async def rejoin_slot(ui, plan, phase, owner, invite, record, deadline):
    prev = (await ui.call("soak_state"))["conversation"]
    group = plan["group"]
    try:
        if phase == "join" and not owner:
            await join(ui, plan, invite, record, deadline)
        elif await visit_latest(ui, group, deadline):
            if owner and phase == "leave":
                if await post(ui, plan, "before", record, deadline) and await membership_visible(ui, plan, False, deadline):
                    await post(ui, plan, "absent", record, deadline)
            elif owner:
                if await membership_visible(ui, plan, True, deadline):
                    await post(ui, plan, "after", record, deadline)
            else:
                await leave(ui, plan, record, deadline)
    finally:
        await ui.call("moderate", close=True)
        await visit_latest(ui, prev, deadline + 3)


def reconcile_rejoin(conn, plan, evidence):
    phases = ("before", "absent", "after")
    roles = {f"rejoin_{phase}_{step}": "owner" for phase in phases for step in ("intent", "published")}
    roles.update({event: "member" for event in ("rejoin_leave_intent", "rejoin_member_absent", "rejoin_join_intent", "rejoin_member_scope")})
    group = plan["group"]
    if set(evidence) != roles.keys() or any(evidence[event]["actor"] != plan[role]["actor"] or evidence[event]["conversation"] != group
                                           for event, role in roles.items()):
        return set(), [["group_rejoin", "missing_or_unexpected_evidence", sorted(evidence)]]
    ids = [evidence[f"rejoin_{phase}_published"]["message"] for phase in phases]
    if (any(evidence[f"rejoin_{phase}_intent"]["sha256"] != text_digest(plan[phase]) for phase in phases) or
            any(evidence[event]["before"] != ids[0] for event in ("rejoin_leave_intent", "rejoin_member_absent")) or
            (evidence["rejoin_member_scope"]["floor"], evidence["rejoin_member_scope"]["message"]) != (ids[1], ids[2])):
        return set(), [["group_rejoin", "intent_or_natural_scope"]]
    rows = [tuple(row) for row in conn.execute("SELECT id,sender_id,body,deleted FROM messages WHERE conversation_id=? ORDER BY id", (group,))]
    expect = [(mid, plan["owner"]["user"], plan[phase], 0) for mid, phase in zip(ids, phases)]
    membership = conn.execute("SELECT joined_message_id FROM conversation_members WHERE conversation_id=? AND user_id=?",
                              (group, plan["member"]["user"])).fetchone()
    if rows != expect or not membership or membership[0] != ids[1]:
        return set(), [["group_rejoin", "server_snapshot"]]
    return set(ids), []
