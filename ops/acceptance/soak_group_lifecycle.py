"""Independent two-role group mute, permission and clear-history workload."""

from soak_interactions import observe, text_digest, visit_latest

GROUP_ROLES = {"owner": 12, "member": 14}
GROUP_CYCLES = {4: "mute", 5: "clear"}
GROUP_TITLE = "独立生命周期验收群"


def group_plan(roster, seed):
    actors = {row["actor"]: row for row in roster}
    owner, member = (actors[GROUP_ROLES[role]] for role in ("owner", "member"))
    if owner["lifecycle_group"] != member["lifecycle_group"]:
        raise ValueError("group lifecycle roles require the same separate conversation")
    return {"group": owner["lifecycle_group"], "owner": owner, "member": member,
            "old": f"清空前消息-{seed}", "blocked": f"被禁言不应发布-{seed}", "new": f"恢复后消息-{seed}"}


async def message_id(ui, text, deadline):
    digest = text_digest(text)
    result = None

    async def found():
        nonlocal result
        state = await ui.call("soak_state")
        result = next((row["id"] for row in state["rows"] if row["id"] and row["sha256"] == digest), None)
        return bool(result)

    return result if await observe(found, deadline) else None


async def send(ui, text):
    await ui.call("draft", text=text, markdown=False)
    return (await ui.call("send"))["enabled"]


async def mute(ui, group, target, deadline):
    await ui.call("group", id=group)
    try:
        async def open_owner():
            data = await ui.call("moderate")
            return data["open"] and data.get("manager") and data.get("owner")

        if not await observe(open_owner, deadline):
            return False
        state = await ui.call("moderate")
        if state["muted"] != target:
            await ui.call("moderate", toggle=True)

        async def changed():
            return (await ui.call("moderate")).get("muted") == target

        return await observe(changed, deadline)
    finally:
        await ui.call("moderate", close=True)


async def group_slot(ui, plan, phase, owner, record, deadline):
    previous = (await ui.call("soak_state"))["conversation"]
    group = plan["group"]
    try:
        if not await visit_latest(ui, group, deadline):
            return
        if phase == "mute" and owner:
            record("group_old_intent", conversation=group, sha256=text_digest(plan["old"]))
            if not await send(ui, plan["old"]) or not (old := await message_id(ui, plan["old"], deadline)):
                return
            record("group_mute_intent", conversation=group, message=old)
            if await mute(ui, group, True, deadline):
                record("group_owner_muted", conversation=group, message=old)
        elif phase == "mute":
            if not (old := await message_id(ui, plan["old"], deadline)):
                return

            async def blocked():
                data = await ui.call("state")
                return "全员禁言" in data["speech"] and not data["sendEnabled"]

            if not await observe(blocked, deadline):
                return
            await ui.call("group", id=group)
            try:
                async def open_member():
                    return (await ui.call("moderate"))["open"]

                if not await observe(open_member, deadline):
                    return
                data = await ui.call("moderate")
                if not data["muted"] or data["manager"] or data["owner"]:
                    return
            finally:
                await ui.call("moderate", close=True)
            await ui.call("draft", text=plan["blocked"], markdown=False)
            loaded = await ui.call("state")
            refused = not loaded["sendEnabled"] and not (await ui.call("send"))["enabled"]
            await ui.call("draft", text="", markdown=False)
            if refused:
                record("group_member_restricted", conversation=group, message=old, blocked_sha256=text_digest(plan["blocked"]))
        elif owner:
            record("group_unmute_intent", conversation=group)
            if not await mute(ui, group, False, deadline):
                return
            record("group_owner_unmuted", conversation=group)
            if (new := await message_id(ui, plan["new"], deadline)) and (old := await message_id(ui, plan["old"], deadline)):
                record("group_owner_kept_history", conversation=group, old=old, message=new)
        else:
            async def allowed():
                data = await ui.call("state")
                return data["enabled"] and not data["speech"]

            if not await observe(allowed, deadline) or not (old := await message_id(ui, plan["old"], deadline)):
                return
            record("group_clear_intent", conversation=group, message=old)
            await ui.call("clear", conv=group)

            async def confirmation():
                return (await ui.call("confirm", accept=False))["open"]

            if not await observe(confirmation, deadline):
                return
            await ui.call("confirm", accept=True)

            async def cleared():
                data = await ui.call("soak_state")
                return data["floor"] == old and not any(row["id"] == old for row in data["rows"])

            if not await observe(cleared, deadline):
                return
            record("group_member_cleared", conversation=group, message=old)
            record("group_new_intent", conversation=group, sha256=text_digest(plan["new"]))
            if await send(ui, plan["new"]) and (new := await message_id(ui, plan["new"], deadline)):
                record("group_member_sent", conversation=group, message=new)
    finally:
        await visit_latest(ui, previous, deadline + 3)


def reconcile_group(conn, plan, evidence):
    roles = {"group_old_intent": "owner", "group_mute_intent": "owner", "group_owner_muted": "owner",
             "group_member_restricted": "member", "group_unmute_intent": "owner", "group_owner_unmuted": "owner",
             "group_clear_intent": "member", "group_member_cleared": "member", "group_new_intent": "member",
             "group_member_sent": "member", "group_owner_kept_history": "owner"}
    group = plan["group"]
    if set(evidence) != roles.keys() or any(evidence[key]["actor"] != plan[role]["actor"] or
                                           evidence[key]["conversation"] != group for key, role in roles.items()):
        return set(), [["group_lifecycle", "missing_or_unexpected_evidence", sorted(evidence)]]
    old, new = evidence["group_owner_kept_history"]["old"], evidence["group_member_sent"]["message"]
    if (any(evidence[key]["message"] != old for key in ("group_mute_intent", "group_owner_muted", "group_member_restricted",
                                                       "group_clear_intent", "group_member_cleared"))
            or evidence["group_owner_kept_history"]["message"] != new
            or evidence["group_member_restricted"]["blocked_sha256"] != text_digest(plan["blocked"])
            or evidence["group_old_intent"]["sha256"] != text_digest(plan["old"])
            or evidence["group_new_intent"]["sha256"] != text_digest(plan["new"])):
        return set(), [["group_lifecycle", "intent_or_natural_model_mismatch"]]
    owner, member = plan["owner"]["user"], plan["member"]["user"]
    messages = [tuple(row) for row in conn.execute("SELECT id,sender_id,body,deleted FROM messages WHERE conversation_id=? ORDER BY id", (group,))]
    if messages != [(old, owner, plan["old"], 0), (new, member, plan["new"], 0)]:
        return set(), [["group_lifecycle", "group_message_snapshot"]]
    members = [tuple(row) for row in conn.execute("SELECT user_id,cleared_message_id FROM conversation_members WHERE conversation_id=? ORDER BY user_id", (group,))]
    if members != sorted([(owner, 0), (member, old)]):
        return set(), [["group_lifecycle", "group_member_snapshot"]]
    return {old, new}, []
