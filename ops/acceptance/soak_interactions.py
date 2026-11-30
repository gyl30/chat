"""Small additional Qt interactions with an intent and separate observations."""

import asyncio
import hashlib
import os
import time


def text_digest(text):
    return hashlib.sha256(text.encode()).hexdigest()


async def observe(check, deadline):
    while time.monotonic() < deadline:
        if await check():
            return True
        await asyncio.sleep(0.15)
    return False


async def bookmark(ui, conversation, message, record, deadline):
    record("interaction_intent", kind="bookmark", conversation=conversation, message=message)
    remaining_ms = int((deadline - time.monotonic()) * 1000)
    if remaining_ms < 2:
        record("interaction_observed", kind="bookmark", ok=False, step="menu-deadline")
        return
    clicked = await ui.call("bookmark_menu", message=message, action="收藏", wait_ms=min(6000, remaining_ms))
    if clicked.get("action") != "收藏":
        record("interaction_observed", kind="bookmark", ok=False, step="open-menu")
        return
    async def saved():
        return (await ui.call("state"))["notice"] == "已收藏"

    if not await observe(saved, deadline):
        record("interaction_observed", kind="bookmark", ok=False, step="save-confirmation")
        return
    await ui.call("bookmarks", open=True)
    try:
        async def visible():
            view = await ui.call("bookmarks")
            return any(row["id"] == message and row["conversation"] == conversation for row in view.get("rows", []))

        ok = await observe(visible, deadline)
    finally:
        await ui.call("bookmarks", close=True)

    # The bookmarks dialog is nested inside the self-profile dialog. Closing
    # just the list leaves a modal that blocks normal message read receipts.
    window = await ui.call("desktop_environment")
    if window.get("modalType") == "profileDialog":
        await ui.call("contacts", closeProfile=True)

    async def back_to_conversation():
        return not (await ui.call("desktop_environment")).get("modalId")

    closed = await observe(back_to_conversation, deadline)
    record("interaction_observed", kind="bookmark", ok=ok and closed,
           step="natural-bookmark-list" if closed else "profile-close")


async def draft_roundtrip(ui, conversation, other, original, journal, record, deadline):
    sha256 = text_digest(original)
    record("interaction_intent", kind="draft_switch", conversation=conversation, sha256=sha256)
    await ui.call("draft", text=original, markdown=False)
    try:
        async def persists():
            return any(row["conversation"] == conversation and row["sha256"] == sha256
                       for row in journal()["drafts"])

        stored = await observe(persists, min(time.monotonic() + 10, deadline))
        switched = (await ui.call("select", conv=other))["ok"]
        returned = (await ui.call("select", conv=conversation))["ok"]
        state = await ui.call("state")
        restored = switched and returned and text_digest(state["draft"]) == sha256
        record("interaction_observed", kind="draft_switch", ok=stored and restored,
               local_persisted=stored, natural_restored=restored, sha256=text_digest(state["draft"]))
    finally:
        await ui.call("draft", text="", markdown=False)


async def visit_latest(ui, conversation, deadline):
    """Normal conversation selection and End navigation, not a model reset."""
    if (await ui.call("soak_state"))["conversation"] != conversation:
        if not (await ui.call("select", conv=conversation))["ok"]:
            return False
    await ui.call("reading", latest=True, activate=True)

    async def ready():
        state = await ui.call("reading")
        return state["ready"] and state["tailLoaded"] and state["scroll"] == state["maximum"]

    return await observe(ready, deadline)


async def read_peer_latest(ui, conversation, user, record, deadline):
    await ui.call("reading", latest=True, activate=True)
    target = None

    async def peer_visible():
        nonlocal target
        state = await ui.call("soak_state")
        if state["conversation"] == conversation:
            target = next((entry["id"] for entry in reversed(state["rows"])
                           if entry["id"] and entry["sender"] != user and not entry["deleted"]), None)
        return target is not None

    if await observe(peer_visible, deadline):
        await read_latest(ui, conversation, target, record, deadline)
    else:
        record("interaction_intent", kind="read_latest", conversation=conversation, message=None)
        record("interaction_observed", kind="read_latest", ok=False, step="missing-natural-peer-message")


async def read_latest(ui, conversation, message, record, deadline):
    record("interaction_intent", kind="read_latest", conversation=conversation, message=message)
    fields = ("read", "viewingLatest", "active", "popup", "tailLoaded", "ready", "scroll", "maximum", "last", "inspectTop", "height")
    initial = await ui.call("reading", latest=True, activate=True, inspect=message)
    state = {}

    async def at_latest():
        nonlocal state
        state = await ui.call("reading", inspect=message)
        return state["viewingLatest"] and state["read"] >= message

    read = await observe(at_latest, deadline)
    record("interaction_observed", kind="read_latest", ok=read, watermark=state.get("read", 0),
           viewing_latest=state.get("viewingLatest", False),
           after_input={key: initial.get(key) for key in fields}, final={key: state.get(key) for key in fields})


async def forward_text(ui, conversation, target, source, user, record, deadline):
    record("interaction_intent", kind="forward_text", conversation=conversation, target=target,
           source=source["id"], sha256=source["sha256"], markdown=source["markdown"])
    mid = source["id"]

    async def select_source():
        await ui.call("multi", key="esc")
        selected = await ui.call("multi", start=mid)
        return selected["selected"] == selected["valid"] == [mid]

    async def picker_open():
        return (await ui.call("forward_picker")).get("open", False)

    confirmed = False
    try:
        # A coordinate-based menu can hit an adjacent message during a live
        # model insert. Use the existing Qt multi-selection path so the stable
        # target is observable before committing a single-message forward.
        if not await observe(select_source, deadline):
            record("interaction_observed", kind="forward_text", ok=False, step="source-selection")
            return
        await ui.call("forward_picker", open=True)
        if not await observe(picker_open, deadline):
            record("interaction_observed", kind="forward_text", ok=False, step="forward-picker")
            return
        confirmed = (await ui.call("forward_picker", target=target)).get("confirmed", False)
        if confirmed:
            async def picker_closed():
                return not await picker_open()

            confirmed = await observe(picker_closed, deadline)
    finally:
        await ui.call("forward_picker", cancel=True)
        await ui.call("multi", key="esc")
    if not confirmed or not (await ui.call("select", conv=target))["ok"]:
        record("interaction_observed", kind="forward_text", ok=False, step="target")
        return
    row = None
    try:
        async def present():
            nonlocal row
            view = await ui.call("soak_state")
            row = next((entry for entry in view["rows"] if entry["id"] and entry["sha256"] == source["sha256"]
                        and entry["sender"] == entry["forwarded_user"] == user), None)
            return row is not None

        seen = await observe(present, deadline)
        record("interaction_observed", kind="forward_text", ok=seen, step="target-model",
               message=row["id"] if row else None, client_id=row["client_id"] if row else None)
    finally:
        await ui.call("select", conv=conversation)


async def poll(ui, conversation, question, record, deadline):
    options = ("下午", "明天", "下周")
    wanted = text_digest(question)
    record("interaction_intent", kind="poll", conversation=conversation, sha256=wanted,
           options=list(options), anonymous=False, choices=2)
    await ui.call("poll_ui", create=True)

    async def composer():
        return (await ui.call("poll_ui")).get("title") == "发起群投票"

    if not await observe(composer, deadline):
        record("interaction_observed", kind="poll", ok=False, step="open-composer")
        return
    try:
        await ui.call("poll_ui", question=question, options="\n".join(options), anonymous=False)
        row = None

        async def published():
            nonlocal row
            state = await ui.call("soak_state")
            row = next((row for row in state["rows"] if row["id"] and row["content"] == "poll" and row["sha256"] == wanted), None)
            return row is not None

        if not await observe(published, deadline):
            record("interaction_observed", kind="poll", ok=False, step="publish")
            return
        await ui.call("poll_ui", message=row["id"], vote=2)

        async def voted():
            state = await ui.call("poll_ui", message=row["id"])
            return state["selection"] == 2 and not state["pending"]

        ok = await observe(voted, deadline)
        record("interaction_observed", kind="poll", ok=ok, step="vote", message=row["id"],
               client_id=row["client_id"], sha256=row["sha256"])
    finally:
        await ui.call("poll_ui", closeComposer=True)


def emit(write_record, log, actor, user, operation):
    def record(event, **fields):
        write_record(log, event, actor=actor, user=user, operation=operation, **fields)
        if event == "interaction_intent":
            os.fsync(log.fileno())
    return record


def reconcile_interactions(conn, intents, observations, roster, archived_body=lambda row: row["body"]):
    issues = []
    added_messages = {}
    allowed_bookmarks = set()
    known_people = {actor["actor"]: actor for actor in roster}
    for operation, entry in intents.items():
        observed = observations.get(operation, {})
        known = known_people.get(entry["actor"], {})
        if (known.get("user") != entry["user"] or entry["conversation"] not in (known.get("group"), known.get("direct"))
                or observed.get("kind") != entry["kind"] or not observed.get("ok")):
            issues.append([operation, "interaction_missing_or_inconsistent", observed.get("step")])
        if entry["kind"] == "bookmark":
            row = conn.execute("SELECT sender_id,conversation_id FROM messages WHERE id=?", (entry["message"],)).fetchone()
            if not row or tuple(row) != (entry["user"], entry["conversation"]):
                issues.append([operation, "unexpected_bookmark_source"])
            allowed_bookmarks.add((entry["user"], entry["message"]))
        elif entry["kind"] == "draft_switch":
            if entry["sha256"] != observed.get("sha256"):
                issues.append([operation, "draft_restored_digest"])
        elif entry["kind"] == "read_latest":
            target = conn.execute("SELECT conversation_id FROM messages WHERE id=?", (entry["message"],)).fetchone()
            row = conn.execute("SELECT last_read_message_id FROM conversation_members WHERE conversation_id=? AND user_id=?",
                               (entry["conversation"], entry["user"])).fetchone()
            if (not target or target[0] != entry["conversation"] or not row or not observed.get("viewing_latest")
                    or not entry["message"] <= observed.get("watermark", 0) <= row[0]):
                issues.append([operation, "read_watermark"])
        elif entry["kind"] == "poll":
            message = observed.get("message")
            row = conn.execute("""
                SELECT m.id,m.sender_id,m.conversation_id,m.body,m.archive_key,m.client_id,p.anonymous,p.multiple,p.closed
                FROM messages m JOIN polls p ON p.message=m.id WHERE m.id=? AND NOT m.deleted AND m.content='poll'
                """, (message,)).fetchone()
            options = [row[0] for row in conn.execute(
                "SELECT label FROM poll_options WHERE message=? ORDER BY position", (message,))]
            votes = [tuple(vote) for vote in conn.execute("SELECT user,choices FROM poll_votes WHERE message=?", (message,))]
            if (not row or row["sender_id"] != entry["user"] or row["conversation_id"] != entry["conversation"]
                    or row["client_id"] != observed.get("client_id") or row["anonymous"] != entry["anonymous"]
                    or row["multiple"] or row["closed"] or text_digest(archived_body(row)) != entry["sha256"]
                    or observed.get("sha256") != entry["sha256"] or options != entry["options"]
                    or votes != [(entry["user"], entry["choices"])]):
                issues.append([operation, "poll_database"])
            else:
                added_messages[operation] = message
        elif entry["kind"] == "forward_text":
            message = observed.get("message")
            row = conn.execute("""
                SELECT id,sender_id,conversation_id,body,archive_key,client_id,forward_source,original_sender,markdown
                FROM messages WHERE id=? AND NOT deleted AND content='message'
                """, (message,)).fetchone()
            if (not row or entry["target"] != known.get("direct") or entry["conversation"] != known.get("group")
                    or tuple(row[field] for field in ("sender_id", "conversation_id", "original_sender", "forward_source", "client_id", "markdown"))
                    != (entry["user"], entry["target"], entry["user"], entry["source"], observed.get("client_id"), entry["markdown"])
                    or text_digest(archived_body(row)) != entry["sha256"]):
                issues.append([operation, "forward_database"])
            else:
                added_messages[operation] = message
        else:
            issues.append([operation, "unknown_interaction"])
    stored = {tuple(row) for row in conn.execute("SELECT user_id,message_id FROM message_bookmarks")}
    if stored != allowed_bookmarks:
        issues.append(["bookmark_database", sorted(allowed_bookmarks - stored), sorted(stored - allowed_bookmarks)])
    if extra := observations.keys() - intents.keys():
        issues.append(["unplanned_interactions", sorted(extra)])
    return issues, added_messages
