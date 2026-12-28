import asyncio
import json
import os
from pathlib import Path
import random
import sys
import tempfile

from websockets.asyncio.client import connect
from websockets.exceptions import ConnectionClosed

from fixture import fixture

STORAGE_METHODS = {
    "begin_attachment", "confirm_attachment", "pause_attachment", "resume_attachment", "query_attachment",
    "cancel_attachment", "get_attachment", "finish_attachment", "begin_avatar_upload", "upload_avatar_chunk",
    "finish_avatar_upload", "cancel_avatar_upload",
}
SESSION_ENDING_SETTLE = 2
SESSION_ENDING = {"logout_session", "revoke_other_login_sessions", "revoke_login_session", "change_password"}
INTEGERS = [0, -1, 1, 2, 3, 4, 5, 7, 255, 256, 65535, 2**31 - 1, 2**31, -2**31, 2**53, 2**63 - 1, -2**63]
RAW_NUMBERS = ["9223372036854775808", "-9223372036854775809", "1e308", "-1e400", "1.5", "-0", "0.0", "1e2", "0x10", "01", "NaN", "Infinity"]
STRINGS = [
    "", " ", "a", "中文", "😀" * 40, "\u0000", "\u202e", "\ud800", "\udfff\ud800", "\\", '"', "a" * 70000, "😀" * 20000,
    "%s%n", "' OR 1=1 --", "../../etc/passwd", "file:///", "x" * 33, "x" * 257, "\u200b", "Ａ" * 64, "\n" * 300,
]


def seeds(ids):
    c, g, m, p, u, v = ids["direct"], ids["group"], ids["message"], ids["poll"], ids["peer"], ids["other"]
    return {
        "authenticate": dict(username=ids["name"], password="pass", device_secret="d" * 64),
        "resume_session": dict(token="t" * 43, device_secret="d" * 64),
        "register": dict(username="r", password="pass"),
        "list_login_sessions": {},
        "revoke_login_session": dict(session=1),
        "revoke_other_login_sessions": {},
        "logout_session": {},
        "change_password": dict(current_password="pass", new_password="pass"),
        "delete_account": dict(password="not-the-password"),
        "send_friend_request": dict(user=v),
        "respond_friend_request": dict(user=v, accept=True),
        "get_friend_requests": {},
        "remove_contact": dict(user=u),
        "begin_avatar_upload": dict(size=100, conversation=g),
        "upload_avatar_chunk": dict(upload=1, offset=0, data="AAAA"),
        "finish_avatar_upload": dict(upload=1),
        "cancel_avatar_upload": dict(upload=1),
        "get_avatar": dict(user=u, revision=0, offset=0),
        "clear_avatar": dict(conversation=g),
        "edit_message": dict(conversation=c, message=m, text="edit"),
        "delete_message": dict(conversation=c, message=m),
        "set_message_reaction": dict(conversation=c, message=m, emoji="👍"),
        "mark_conversations_read": dict(conversations=[c, g]),
        "get_user_profile": dict(user=u),
        "set_user_profile": dict(nickname="n", signature="s"),
        "set_notification_level": dict(conversation=c, level=2, until=0),
        "set_unread_mark": dict(conversation=c, marked=True),
        "set_conversation_pinned": dict(conversation=c, pinned=True),
        "clear_history": dict(conversation=c, through=m),
        "hide_conversation": dict(conversation=c),
        "create_conversation_folder": dict(name="f"),
        "rename_conversation_folder": dict(folder=ids["folder"], name="g"),
        "delete_conversation_folder": dict(folder=ids["folder"]),
        "reorder_conversation_folder": dict(folder=ids["folder"], up=True),
        "move_conversation_to_folder": dict(conversation=c, folder=ids["folder"]),
        "set_friend_remark": dict(user=u, remark="r"),
        "move_friend": dict(user=u, group="grp"),
        "create_friend_group": dict(name="grp2"),
        "rename_friend_group": dict(group="grp", name="grp3"),
        "delete_friend_group": dict(group="grp"),
        "get_contacts": {},
        "open_direct_conversation": dict(user=u),
        "create_group": dict(title="t", members=[u]),
        "create_channel": dict(title="news"),
        "list_channels": dict(query="news"),
        "subscribe_channel": dict(conversation=ids["channel"]),
        "unsubscribe_channel": dict(conversation=ids["channel"]),
        "delete_channel": dict(conversation=ids["owned_channel"]),
        "get_members": dict(conversation=g),
        "get_group_invite": dict(conversation=g),
        "create_group_invite": dict(conversation=g),
        "revoke_group_invite": dict(conversation=g),
        "join_group": dict(token=ids["token"]),
        "set_group_join_approval": dict(conversation=g, required=True),
        "get_group_join_requests": dict(conversation=g, before=1),
        "respond_group_join_request": dict(conversation=g, user=v, accept=True),
        "set_group_member_mute": dict(conversation=g, user=u, seconds=60),
        "set_group_mute": dict(conversation=g, muted=True),
        "dissolve_group": dict(conversation=g),
        "set_group_admin": dict(conversation=g, user=u, admin=True),
        "rename_group": dict(conversation=g, title="t2"),
        "invite_group_members": dict(conversation=g, members=[v]),
        "leave_group": dict(conversation=g),
        "transfer_group_owner": dict(conversation=g, user=u),
        "remove_group_member": dict(conversation=g, user=u),
        "pin_group_message": dict(conversation=g, message=p),
        "unpin_group_message": dict(conversation=g),
        "set_group_announcement": dict(conversation=g, text="a"),
        "set_group_description": dict(conversation=g, text="d"),
        "get_conversations": dict(before=dict(activity=1, id=c, pinned=False), include_hidden=True),
        "set_draft": dict(conversation=c, text="d", reply_to=m, markdown=True, mention_all=False, edited=1_700_000_000_000),
        "get_drafts": {},
        "block_user": dict(user=v),
        "unblock_user": dict(user=v),
        "list_blocked_users": {},
        "set_message_bookmark": dict(message=m, bookmarked=True),
        "get_message_bookmark": dict(message=m),
        "list_message_bookmarks": dict(query="q", before=m),
        "get_poll": dict(conversation=g, message=p),
        "vote_poll": dict(conversation=g, message=p, choices=1),
        "close_poll": dict(conversation=g, message=p),
        "get_poll_voters": dict(conversation=g, message=p, option=0, after=0),
        "get_forwarded_messages": dict(conversation=c, message=ids["bundle"], after=0),
        "get_messages": dict(conversation=c, before=m, after=0, around=m, query="m", category="file", capture_unread=True, limit=5),
        "search_messages": dict(conversation=c, query="m"),
        "search_all_messages": dict(query="m", before=m, conversation=c, category="link", sender=u, start=0, end=2**40, mentions_me=True),
        "message_search_scopes": {},
        "get_presence": {},
        "mark_read": dict(conversation=c, message=m),
        "set_typing": dict(conversation=c, typing=True),
        "begin_attachment": dict(conversation=c, client_id=9, size=10, filename="a.txt", media_type="text/plain", checksum="0" * 64),
        "confirm_attachment": dict(upload=1, number=1, etag="e"),
        "pause_attachment": dict(upload=1),
        "resume_attachment": dict(upload=1),
        "query_attachment": dict(upload=1),
        "cancel_attachment": dict(upload=1),
        "get_attachment": dict(conversation=c, message=m, item=0),
        "send_message": dict(conversation=g, text="x", client_id=1, reply_to=m, markdown=True, mention_all=False),
        "finish_attachment": dict(upload=1, reply_to=m, caption="c"),
        "search_users": dict(query="u"),
    }


def variants(ids):
    c = ids["direct"]
    voice = dict(conversation=c, client_id=9, size=10, filename="voice.m4a", media_type="audio/mp4", checksum="0" * 64)
    return {
        "begin_attachment": [
            dict(voice, voice=dict(duration_ms=3000, waveform="00ff" * 8)),
            dict(voice, size=8 * 1024 * 1024, voice=dict(duration_ms=600000, waveform="ff" * 64)),
            dict(voice, conversation=ids["group"], voice=dict(duration_ms=1, waveform="00")),
            dict(voice, media_type="application/octet-stream", voice=dict(duration_ms=3000, waveform="00")),
            dict(voice, voice=dict(duration_ms=2**63 - 1, waveform="zz", extra=None)),
        ],
    }


def load_corpus(path):
    corpus = {}
    if path and Path(path).exists():
        for line in open(path, encoding="utf-8"):
            record = json.loads(line)
            corpus.setdefault(record["method"], []).append(record["params"])
    return corpus


class Raw:
    def __init__(self, text):
        self.text = text


def deep(depth, kind):
    return Raw(("[" * depth + "]" * depth) if kind else ('{"a":' * depth + "1" + "}" * depth))


def wild(rng, ids):
    pool = [ids[k] for k in ("direct", "group", "message", "poll", "peer", "other", "foreign", "foreign_message", "bundle",
                             "departed", "departed_direct", "departed_message")]
    choice = rng.randrange(12)
    if choice < 3:
        return rng.choice(INTEGERS + pool)
    if choice == 3:
        return Raw(rng.choice(RAW_NUMBERS))
    if choice < 6:
        return rng.choice(STRINGS)
    if choice == 6:
        return rng.choice([None, True, False, [], {}, 1.5, -0.5])
    if choice == 7:
        return [rng.choice(INTEGERS + pool) for _ in range(rng.choice([1, 2, 50, 1000, 20000]))]
    if choice == 8:
        return deep(rng.choice([64, 1000, 5000]), rng.random() < 0.5)
    if choice == 9:
        return {"activity": rng.choice(INTEGERS), "id": rng.choice(pool), "pinned": rng.choice([True, 1, None])}
    if choice == 10:
        return [rng.choice(STRINGS) for _ in range(rng.choice([1, 3, 11, 200]))]
    return rng.choice(pool)


def mutate(rng, params, ids):
    params = dict(params)
    for _ in range(rng.choice([1, 1, 1, 2, 3])):
        op = rng.randrange(6)
        keys = list(params)
        if op < 3 and keys:
            params[rng.choice(keys)] = wild(rng, ids)
        elif op == 3 and keys:
            del params[rng.choice(keys)]
        elif op == 4:
            params[rng.choice(["x", "conversation", "message", "user", "upload", "id", "__proto__", ""])] = wild(rng, ids)
        else:
            if keys:
                key = rng.choice(keys)
                params[key] = rng.choice([ids["foreign"], ids["foreign_message"], ids["group"], ids["message"],
                                          ids["departed"], ids["departed_direct"], ids["departed_message"]])
    return params


def encode(value):
    if isinstance(value, Raw):
        return value.text
    if isinstance(value, dict):
        return "{" + ",".join(json.dumps(k) + ":" + encode(v) for k, v in value.items()) + "}"
    if isinstance(value, list):
        return "[" + ",".join(encode(v) for v in value) + "]"
    return json.dumps(value)


def request_text(rng, ident, method, params):
    shape = rng.randrange(20)
    if shape == 0:
        body = encode([v for v in params.values()]) if params else "[]"
    elif shape == 1:
        body = encode(params)[:-1] + (',"' + next(iter(params)) + '":' + encode(wild(rng, {**FALLBACK})) + "}" if params else "}")
    else:
        body = encode(params)
    return f'{{"jsonrpc":"2.0","id":{ident},"method":{json.dumps(method)},"params":{body}}}'


LIMIT = 64 * 1024
FALLBACK = dict(direct=1, group=2, message=1, poll=1, peer=2, other=3, foreign=4, foreign_message=1, bundle=1, departed=5,
                departed_direct=3, departed_message=1)

ENVELOPES = [
    "", " ", "{", "[]", "[1]", "null", "1", '"x"', "{}", '{"jsonrpc":"2.0"}', '{"jsonrpc":"1.0","id":1,"method":"get_contacts"}',
    '{"jsonrpc":"2.0","id":{},"method":"get_contacts"}', '{"jsonrpc":"2.0","id":[1],"method":"get_contacts"}',
    '{"jsonrpc":"2.0","id":1,"method":1}', '{"jsonrpc":"2.0","id":1,"method":"get_contacts","params":1}',
    '{"jsonrpc":"2.0","id":1,"method":"get_contacts","params":"x"}', '{"jsonrpc":"2.0","method":"get_contacts"}',
    '{"jsonrpc":"2.0","id":1e999,"method":"get_contacts"}', '{"jsonrpc":"2.0","id":"\\ud800","method":"get_contacts"}',
    '{"jsonrpc":"2.0","id":1,"method":"get_contacts"} trailing', '{"jsonrpc":"2.0","id":1,"id":2,"method":"get_contacts"}',
    '{"jsonrpc":"2.0","id":1,"method":"get_contacts","method":"get_presence"}', '{"jsonrpc":"2.0","id":1,"method":"' + "m" * 60000 + '"}',
    '[{"jsonrpc":"2.0","id":1,"method":"get_contacts"}]', '{"jsonrpc":"2.0","id":-0,"method":"get_contacts"}',
    '{"jsonrpc":"2.0","id":1.0000000000000000001,"method":"get_contacts"}', '{"jsonrpc":"2.0","id":null,"method":"get_contacts"}',
    '{"jsonrpc":"2.0","id":1,"method":"get_contacts","params":' + "[" * 20000 + "]" * 20000 + "}",
    '{"jsonrpc":"2.0","id":1,"method":"get_contacts","params":{"a":"\\u0000"}}', "\ufeff{}",
    '{"jsonrpc":"2.0","id":1,"method":"get_contacts","params":{' + ",".join(f'"k{i}":{i}' for i in range(5000)) + "}}",
]


class Findings:
    def __init__(self, path):
        self.path = path
        self.items = []

    def add(self, kind, **context):
        record = dict(kind=kind, **context)
        self.items.append(record)
        with open(self.path, "a", encoding="utf-8") as out:
            out.write(json.dumps(record, ensure_ascii=False)[:4000] + "\n")
        print("FINDING", kind, json.dumps(context, ensure_ascii=False)[:400], flush=True)


async def recv_until(ws, ident, timeout=20):
    events = []
    while True:
        frame = await asyncio.wait_for(ws.recv(), timeout)
        message = json.loads(frame)
        if "method" in message and "id" not in message:
            events.append(message)
            continue
        if message.get("id") == ident:
            return message, events
        events.append(message)


async def prepare(login, round_index):
    tag = f"r{round_index}"
    a = await login(f"{tag}a", "a", True)
    b = await login(f"{tag}b", "b", True)
    c = await login(f"{tag}c", "c", True)
    x = await login(f"{tag}x", "e", True)
    d = await login(f"{tag}d", "d", True)
    ia = (await a.ok("search_users", query=f"{tag}b"))["users"]
    peer = next(u["id"] for u in ia if u["username"] == f"{tag}b")
    other = next(u["id"] for u in (await a.ok("search_users", query=f"{tag}c"))["users"] if u["username"] == f"{tag}c")
    foreigner = next(u["id"] for u in (await a.ok("search_users", query=f"{tag}x"))["users"] if u["username"] == f"{tag}x")
    await a.ok("send_friend_request", user=peer)
    await b.ok("respond_friend_request", user=(await b.ok("get_friend_requests"))["incoming"][0]["user"]["id"], accept=True)
    departed = next(u["id"] for u in (await a.ok("search_users", query=f"{tag}d"))["users"] if u["username"] == f"{tag}d")
    owner = next(u["id"] for u in (await d.ok("search_users", query=f"{tag}a"))["users"] if u["username"] == f"{tag}a")
    await d.ok("send_friend_request", user=owner)
    await a.ok("respond_friend_request", user=departed, accept=True)
    direct = (await a.ok("open_direct_conversation", user=peer))["conversation"]
    departed_direct = (await a.ok("open_direct_conversation", user=departed))["conversation"]
    group = (await a.ok("create_group", title="g", members=[peer, departed]))["conversation"]
    channel = (await b.ok("create_channel", title="news"))["conversation"]
    owned_channel = (await a.ok("create_channel", title="news"))["conversation"]
    departed_message = (await d.ok("send_message", conversation=departed_direct, text="bye", client_id=1))["id"]
    await d.ok("send_message", conversation=group, text="bye", client_id=2)
    await d.ok("delete_account", password="pass")
    await c.ok("block_user", user=owner)
    message = (await a.ok("send_message", conversation=direct, text="m1", client_id=1))["id"]
    second = (await b.ok("send_message", conversation=direct, text="m2 https://x.test", client_id=2))["id"]
    poll = (await a.ok("send_message", conversation=group, text="q", poll_options=["1", "2"], client_id=3))["id"]
    bundle = (await a.ok("send_message", conversation=group, bundle=[message, second], client_id=4))["id"]
    token = (await a.ok("create_group_invite", conversation=group))["token"]
    await a.ok("create_conversation_folder", name="f")
    folder = (await a.ok("get_conversations")).get("folders", [{"id": 1}])[0]["id"]
    await a.ok("create_friend_group", name="grp")
    await x.ok("send_friend_request", user=other)
    await c.ok("respond_friend_request", user=foreigner, accept=True)
    xd_peer = (await x.ok("create_group", title="x", members=[other]))["conversation"]
    foreign_message = (await x.ok("send_message", conversation=xd_peer, text="secret", client_id=1))["id"]
    for client in (a, b, c, x, d):
        await client.ws.close()
    return dict(
        channel=channel, owned_channel=owned_channel,
        name=f"{tag}a", direct=direct, group=group, message=message, poll=poll, peer=peer, other=other, bundle=bundle,
        token=token, folder=folder, foreign=xd_peer, foreign_message=foreign_message, foreigner=foreigner,
        departed=departed, departed_direct=departed_direct, departed_message=departed_message,
    )


def closed_unexpectedly(batch):
    oversized = any(len(t.encode()) > LIMIT for _, t in batch)
    return not oversized and not any(m in SESSION_ENDING for m, _ in batch)


def judge(message, frame, method, text, findings, stats):
    stats["methods"].add(method)
    if "error" not in message:
        stats["ok"] += 1
        return
    code = message["error"]["code"]
    stats["codes"][code] = stats["codes"].get(code, 0) + 1
    if code == -32000 and method not in STORAGE_METHODS:
        findings.add("server_error", method=method, request=text[:1500], response=frame[:300])


async def drain(ws, pending, findings, stats, notices):
    while pending:
        try:
            frame = await asyncio.wait_for(ws.recv(), 30)
        except asyncio.TimeoutError:
            for method, text in pending.values():
                findings.add("no_response", method=method, request=text[:1500])
            return False
        message = json.loads(frame)
        if "id" not in message:
            notices.append(message.get("method"))
            continue
        if message["id"] not in pending:
            findings.add("unknown_id", response=frame[:500])
            continue
        method, text = pending.pop(message["id"])
        judge(message, frame, method, text, findings, stats)
    return True


async def fuzz_session(url, rng, ids, corpus, steps, findings, stats):
    templates = seeds(ids)
    extra = variants(ids)
    methods = sorted(templates)
    async with connect(url, max_size=None) as ws:
        await ws.send(json.dumps(dict(jsonrpc="2.0", id=0, method="authenticate",
                                      params=dict(username=ids["name"], password="pass", device_secret="d" * 64))))
        assert "result" in (await recv_until(ws, 0))[0]
        pending = {}
        batch = []
        notices = []
        try:
            for ident in range(1, steps + 1):
                method = rng.choice(methods)
                if method in SESSION_ENDING and rng.random() < 0.8:
                    continue
                base = rng.choice(corpus.get(method, []) + [templates[method]] * 2 + extra.get(method, []))
                params = mutate(rng, base, ids) if rng.random() < 0.85 else base
                text = request_text(rng, ident, method, params)
                if len(text.encode()) > LIMIT and rng.random() < 0.9:
                    continue
                pending[ident] = (method, text)
                batch.append((method, text))
                await ws.send(text)
                stats["sent"] += 1
                if len(pending) >= rng.choice([1, 1, 4, 16]):
                    if not await drain(ws, pending, findings, stats, notices):
                        return
                    if any(m in SESSION_ENDING for m, _ in batch):
                        return
                    batch = []
            await drain(ws, pending, findings, stats, notices)
        except ConnectionClosed as error:
            if closed_unexpectedly(batch):
                findings.add("connection_closed", code=error.rcvd.code if error.rcvd else None,
                             sent=f"{error.sent.code} {error.sent.reason}" if error.sent else None, detail=repr(error),
                             cause=repr(error.__cause__), notices=notices[-8:], sizes=[len(t.encode()) for _, t in batch],
                             requests=[t[:300] for _, t in batch])
        finally:
            if any(m in SESSION_ENDING for m, _ in pending.values()):
                await asyncio.sleep(SESSION_ENDING_SETTLE)


def substitutions(templates, ids):
    replacements = (ids["departed"], ids["departed_direct"], ids["departed_message"], ids["other"])
    skipped = SESSION_ENDING | {"delete_account"}
    for method in sorted(set(templates) - skipped):
        for key, value in templates[method].items():
            if isinstance(value, int) and not isinstance(value, bool) or isinstance(value, list) and value:
                for replacement in replacements:
                    yield method, {**templates[method], key: [replacement] if isinstance(value, list) else replacement}


async def sweep_departed(url, ids, findings, stats):
    async with connect(url, max_size=None) as ws:
        await ws.send(json.dumps(dict(jsonrpc="2.0", id=0, method="authenticate",
                                      params=dict(username=ids["name"], password="pass", device_secret="d" * 64))))
        assert "result" in (await recv_until(ws, 0))[0]
        for ident, (method, params) in enumerate(substitutions(seeds(ids), ids), 1):
            text = json.dumps(dict(jsonrpc="2.0", id=ident, method=method, params=params))
            await ws.send(text)
            stats["sent"] += 1
            pending = {ident: (method, text)}
            if not await drain(ws, pending, findings, stats, []):
                return


async def fuzz_envelopes(url, rng, findings, steps):
    async with connect(url, max_size=None) as ws:
        for step in range(steps):
            text = rng.choice(ENVELOPES)
            if rng.random() < 0.5:
                data = bytearray(text.encode())
                for _ in range(rng.randint(1, 4)):
                    if data:
                        data[rng.randrange(len(data))] = rng.randrange(256)
                text = data.decode("utf-8", "replace")
            try:
                if rng.random() < 0.15:
                    await ws.send(text.encode("utf-8", "surrogatepass"))
                else:
                    await ws.send(text.encode("utf-8", "surrogatepass").decode("utf-8", "replace"))
                sentinel = f"s{step}"
                await ws.send(json.dumps(dict(jsonrpc="2.0", id=sentinel, method="get_presence", params={})))
                response, _ = await recv_until(ws, sentinel, 20)
                if response.get("error", {}).get("code") not in (None, -32001):
                    findings.add("sentinel_error", envelope=text[:600], response=json.dumps(response)[:300])
            except ConnectionClosed:
                return None if len(text.encode("utf-8", "surrogatepass")) > LIMIT else text
            except asyncio.TimeoutError:
                findings.add("sentinel_timeout", envelope=text[:600])
                return text
    return None


ENVELOPE_IDS = [
    ('{"jsonrpc":"2.0","id":6,"method":"get_poll","params":null}', 6),
    ('{"jsonrpc":"2.0","params":null,"id":"x7","method":"get_poll"}', "x7"),
    ('{"jsonrpc":"2.0","id":8,"method":1}', 8),
    ('{"jsonrpc":"1.0","id":9,"method":"get_contacts"}', 9),
    ('{"jsonrpc":"2.0","id":10}', 10),
    ('{"jsonrpc":"2.0","id":{},"method":"get_contacts"}', None),
    ('{"jsonrpc":"2.0","id":11,"method":"get_contacts","params":[}', None),
]


async def envelope_conformance(client, findings):
    for text, expected in ENVELOPE_IDS:
        await client.ws.send(text)
        response = json.loads(await asyncio.wait_for(client.ws.recv(), 20))
        if "error" not in response or response.get("id") != expected:
            findings.add("envelope_id", request=text, response=json.dumps(response)[:300])


async def health(login, round_index, findings):
    probe = await login(f"h{round_index}", "f", True)
    await probe.ok("get_conversations")
    await probe.ok("search_all_messages", query="m")
    await probe.ws.close()


async def main():
    seed = int(sys.argv[1]) if len(sys.argv) > 1 else 1
    rounds = int(sys.argv[2]) if len(sys.argv) > 2 else 20
    steps = int(sys.argv[3]) if len(sys.argv) > 3 else 400
    out = Path(os.environ.get("FUZZ_OUT", tempfile.mkdtemp(prefix="chat-fuzz-")))
    out.mkdir(parents=True, exist_ok=True)
    findings = Findings(out / "findings.jsonl")
    corpus = load_corpus(os.environ.get("FUZZ_CORPUS"))
    stats = dict(sent=0, ok=0, codes={}, methods=set())
    stderr = open(out / "server.stderr", "wb")
    rng = random.Random(seed)
    async with fixture(stderr=stderr) as (db, login, a, b, direct, pid):
        await envelope_conformance(a, findings)
        port = a.ws.remote_address[1]
        url = f"ws://127.0.0.1:{port}/ws"
        for round_index in range(rounds):
            ids = await prepare(login, round_index)
            for session in range(3):
                await fuzz_session(url, rng, ids, corpus, steps // 3, findings, stats)
            await sweep_departed(url, ids, findings, stats)
            closed = await fuzz_envelopes(url, rng, findings, 40)
            if closed is not None:
                findings.add("envelope_closed", envelope=closed[:600])
            await health(login, round_index, findings)
            print(f"round {round_index} sent={stats['sent']} ok={stats['ok']} findings={len(findings.items)}", flush=True)
    stderr.close()
    log = (out / "server.stderr").read_bytes().decode("utf-8", "replace")
    for marker in ("AddressSanitizer", "runtime error:", "LeakSanitizer", "terminate called"):
        if marker in log:
            findings.add("sanitizer", marker=marker, excerpt=log[log.index(marker) - 200:log.index(marker) + 3000])
    print(json.dumps(dict(seed=seed, sent=stats["sent"], ok=stats["ok"], codes=stats["codes"], methods=len(stats["methods"]),
                          findings=len(findings.items), out=str(out))))
    return 1 if findings.items else 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
