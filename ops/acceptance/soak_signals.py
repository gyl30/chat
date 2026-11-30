"""Exercise a native Qt mention followed by the recipient's emoji reaction."""

from soak_interactions import observe, text_digest

SIGNAL_CYCLE = 13
SIGNAL_WRITER = 8
SIGNAL_PEER = 10
EMOJI = "👍"


def signal_plan(roster):
    actors = {row["actor"]: row for row in roster}
    writer, peer = actors[SIGNAL_WRITER], actors[SIGNAL_PEER]
    return {"writer": writer, "peer": peer, "group": writer["group"], "body": f"@{peer['name']} "}


async def signal_slot(ui, plan, writing, record, deadline):
    writer, peer = plan["writer"], plan["peer"]
    expected = text_digest(plan["body"])
    if writing:
        record("signal_intent", conversation=plan["group"], sha256=expected,
               member=peer["user"], emoji=EMOJI)
        await ui.call("draft", text="", markdown=False)
        name = peer["name"]
        label = None

        async def candidate():
            nonlocal label
            labels = (await ui.call("mention"))["labels"]
            label = next((value for value in labels if value == name or value.endswith(f" (@{name})")), None)
            return label is not None

        if not await observe(candidate, deadline):
            return
        await ui.call("mention", choose=label)
        if (await ui.call("state"))["draft"] != plan["body"] or not (await ui.call("send"))["enabled"]:
            return

    message = None

    async def received():
        nonlocal message
        state = await ui.call("soak_state")
        if state["conversation"] != plan["group"]:
            return False
        message = next((row["id"] for row in state["rows"] if row["id"] and row["sender"] == writer["user"]
                        and row["sha256"] == expected and not row["deleted"]), None)
        return message is not None

    if not await observe(received, deadline):
        return
    if not writing:
        record("signal_peer_message", message=message, sha256=expected)
        await ui.call("reaction", id=message, choose=EMOJI)

    actual = None

    async def shown():
        nonlocal actual
        current = await ui.call("reaction", id=message)
        actual = next((r["emoji"] for r in current["groups"] if peer["user"] in r["users"]), None)
        return current["shown"] and actual == EMOJI

    if await observe(shown, deadline):
        record("signal_writer_reaction" if writing else "signal_peer_reaction", message=message, emoji=actual)


def reconcile_signals(conn, plan, evidence):
    writer, peer = plan["writer"], plan["peer"]
    actors = {"signal_intent": writer["actor"], "signal_peer_message": peer["actor"],
              "signal_writer_reaction": writer["actor"], "signal_peer_reaction": peer["actor"]}
    if set(evidence) != actors.keys() or any(evidence[key]["actor"] != actor for key, actor in actors.items()):
        return None, [["mention_reaction", "missing_or_unexpected_evidence", sorted(evidence)]]
    intent = evidence["signal_intent"]
    expected = text_digest(plan["body"])
    if (intent["conversation"], intent["sha256"], intent["member"], intent["emoji"]) != (
            plan["group"], expected, peer["user"], EMOJI):
        return None, [["mention_reaction", "intent_mismatch"]]
    seen = evidence["signal_peer_message"]
    message = seen["message"]
    if seen["sha256"] != expected or any((evidence[key]["message"], evidence[key]["emoji"]) != (message, EMOJI)
                                         for key in ("signal_writer_reaction", "signal_peer_reaction")):
        return None, [["mention_reaction", "natural_model_mismatch"]]
    row = conn.execute("SELECT conversation_id,sender_id,body,deleted FROM messages WHERE id=?", (message,)).fetchone()
    mentions = [tuple(r) for r in conn.execute("SELECT user_id FROM message_mentions WHERE message_id=?", (message,))]
    reactions = [tuple(r) for r in conn.execute("SELECT user_id,emoji FROM message_reactions WHERE message_id=?", (message,))]
    if not row or tuple(row) != (plan["group"], writer["user"], plan["body"], 0) or mentions != [(peer["user"],)] or reactions != [(peer["user"], EMOJI)]:
        return None, [["mention_reaction", "server_snapshot"]]
    return message, []
