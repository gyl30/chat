"""Qt profile mutation and independent peer evidence for a single planned writer."""

import asyncio
import time

from avatars import png_size
from group_profiles import png
from soak_interactions import observe, text_digest


def profile_intent(operation, user, rgb):
    return {"kind": "profile_avatar", "user": user,
            "nickname": f"压测 {operation}", "signature": f"资料校验 {operation}",
            "pixel": "#ff" + bytes(rgb).hex()}


def scheduled_profile(roster, seed):
    """One write per account so its committed revision survives in the final snapshot."""
    writer, peer = (next(person for person in roster if person["actor"] == actor) for actor in (8, 10))
    intent = profile_intent(f"{seed}-8-6", writer["user"], (16, 132, 211))
    return {"cycle": 6, "writer": writer, "peer": peer, "intent": intent}


def avatar_input(intent):
    return png(tuple(bytes.fromhex(intent["pixel"][3:])))


async def profile_avatar(ui, intent, image, record, deadline):
    async def editor():
        return (await ui.call("contacts")).get("canEdit")

    async def saved():
        result = await ui.call("contacts")
        return (result.get("profile"), result.get("signature")) == (intent["nickname"], intent["signature"])

    async def uploaded():
        result = await ui.call("contacts", avatarUser=intent["user"])
        return result.get("avatarEditable") and result.get("avatarPixel") == intent["pixel"]

    image.write_bytes(avatar_input(intent))
    record("profile_intent", **intent)
    await ui.call("contacts", selfProfile=True)
    step = "editor"
    try:
        if not await observe(editor, deadline):
            return False
        step = "save"
        await ui.call("contacts", nickname=intent["nickname"], signature=intent["signature"])
        if not await observe(saved, deadline):
            return False
        step = "avatar"
        await ui.call("contacts", avatar=str(image))
        if not await observe(uploaded, deadline):
            return False
        step = "complete"
        return True
    finally:
        await ui.call("contacts", closeProfile=True)
        record("profile_observation", user=intent["user"], step=step, ok=step == "complete")


async def run_profile_slot(ui, planned, actor, image, record, start, interval):
    writer, peer, intent = (planned[key] for key in ("writer", "peer", "intent"))
    deadline = start + interval * 0.88
    if actor == writer["actor"]:
        await asyncio.sleep(max(0, start + interval * 0.64 - time.monotonic()))
        await profile_avatar(ui, intent, image, record, deadline)
    elif actor == peer["actor"]:
        await ui.call("contacts", open=True)
        await ui.call("contacts", profile=True)
        try:
            async def original_card():
                return (await ui.call("contacts")).get("profile") == writer["name"]

            if await observe(original_card, start + interval * 0.64):
                await observe_peer(ui, intent, record, deadline)
            else:
                record("profile_peer", user=intent["user"], ok=False, step="initial_card")
        finally:
            await ui.call("contacts", closeProfile=True)


async def observe_peer(ui, intent, record, deadline):
    """Observe an already open card for the writer; never refresh it to make the check pass."""
    observed = {}

    async def matches():
        result = await ui.call("contacts", avatarUser=intent["user"])
        observed.update(nickname=result.get("profile", ""), signature=result.get("signature", ""),
                        pixel=result.get("avatarPixel"))
        return all(observed[key] == intent[key] for key in observed)

    ok = await observe(matches, deadline)
    record("profile_peer", user=intent["user"], ok=ok,
           nickname_sha256=text_digest(observed.get("nickname", "")),
           signature_sha256=text_digest(observed.get("signature", "")), pixel=observed.get("pixel"))
    return ok


def check_profile(conn, planned, evidence):
    writer, peer, expected = (planned[key] for key in ("writer", "peer", "intent"))
    if set(evidence) != {"profile_intent", "profile_observation", "profile_peer"}:
        return [["profile_avatar", "missing_or_unexpected_evidence", sorted(evidence)]]
    intent, local, remote = (evidence[k] for k in ("profile_intent", "profile_observation", "profile_peer"))
    issues = []
    if (any(intent.get(key) != value for key, value in expected.items()) or
            (intent.get("actor"), local.get("actor"), remote.get("actor")) != (writer["actor"], writer["actor"], peer["actor"]) or
            not local.get("ok") or not remote.get("ok") or not intent["utc"] <= remote["utc"] or
            (remote.get("nickname_sha256"), remote.get("signature_sha256"), remote.get("pixel")) !=
            (text_digest(expected["nickname"]), text_digest(expected["signature"]), expected["pixel"])):
        issues.append(["profile_avatar", "intent_or_client_observation"])
    row = conn.execute("""
        SELECT u.nickname,u.signature,u.avatar_revision,a.media_type,a.data
        FROM users u JOIN user_avatars a ON a.user_id=u.id WHERE u.id=?
        """, (writer["user"],)).fetchone()
    if (not row or tuple(row[:4]) != (expected["nickname"], expected["signature"], 1, "image/png") or
            png_size(row[4]) != (256, 256)):
        issues.append(["profile_avatar", "server_snapshot"])
    return issues
