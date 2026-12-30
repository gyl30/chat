import asyncio
from contextlib import asynccontextmanager, suppress
import json
from pathlib import Path
import sqlite3
import sys
import tempfile
import time

from websockets.asyncio.server import serve
from websockets.exceptions import ConnectionClosed

ME, PEER = 1, 2


class Peer:
    def __init__(self):
        self.ws = None
        self.epoch = "e1"
        self.requests = asyncio.Queue()
        self.log = []
        self.auto = {
            "authenticate": {"authenticated": True, "user": ME, "token": "t" * 43},
            "resume_session": {"authenticated": True, "user": ME},
            "logout_session": {},
        }

    async def handle(self, ws):
        self.ws = ws
        with suppress(ConnectionClosed):
            async for frame in ws:
                packet = json.loads(frame)
                self.log.append(packet)
                if packet["method"] in self.auto:
                    await self.reply(packet, self.auto[packet["method"]])
                elif packet["method"] in ("sync", "get_messages", "mark_read", "clear_history", "send_message", "vote_poll", "resume_session"):
                    self.requests.put_nowait(packet)
                else:
                    await self.fail(packet, -32601)

    async def reply(self, packet, result):
        await self.ws.send(json.dumps({"jsonrpc": "2.0", "id": packet["id"], "result": result}))

    async def fail(self, packet, code):
        await self.ws.send(json.dumps({"jsonrpc": "2.0", "id": packet["id"], "error": {"code": code, "message": "no"}}))

    async def event(self, method, **params):
        await self.ws.send(json.dumps({"jsonrpc": "2.0", "method": method, "params": params}))

    async def expect(self, method, **params):
        packet = await asyncio.wait_for(self.requests.get(), 5)
        assert packet["method"] == method and packet["params"] == params, packet
        return packet

    async def sync(self, since, revision, *conversations, **fields):
        packet = await self.expect("sync", since=since)
        await self.reply(packet, self.list(revision, *conversations, **fields))

    def list(self, revision, *conversations, **fields):
        return {
            "epoch": self.epoch,
            "revision": revision,
            "more": False,
            "reset": False,
            "server_time": int(time.time() * 1000) + 60000,
            "folders": [{"id": 1, "name": "工作"}],
            "removed": [],
            "people": [],
            "conversations": list(conversations),
            **fields,
        }

    async def quiet(self, seconds=0.4):
        await asyncio.sleep(seconds)
        assert self.requests.empty(), self.requests.get_nowait()


class Probe:
    def __init__(self, process):
        self.process = process

    def do(self, op, **fields):
        self.process.stdin.write(json.dumps({"op": op, **fields}).encode() + b"\n")

    async def next(self, event, **wanted):
        while True:
            line = await asyncio.wait_for(self.process.stdout.readline(), 6)
            assert line, (await self.process.stderr.read()).decode()
            value = json.loads(line)
            assert value["event"] != "error" or event == "error", value
            if value["event"] == event:
                assert all(value.get(key) == item for key, item in wanted.items()), (wanted, value)
                return value


def message(id, revision, conversation=10, sender=PEER, **fields):
    return {
        "id": id,
        "conversation": conversation,
        "from": sender,
        "username": f"u{sender}",
        "nickname": f"n{sender}",
        "timestamp": id * 1000,
        "text": f"m{id}",
        "revision": revision,
        "deleted": False,
        "edited_at": None,
        "reply": None,
        "reaction_revision": 0,
        "reactions": [],
        "mentions": [],
        "avatar_revision": 0,
        "has_avatar": False,
        "content": "message",
        **fields,
    }


def quote(id, **fields):
    return {"id": id, "from": PEER, "username": "u2", "nickname": "n2", "text": f"m{id}", "edited_at": None, "deleted": False, **fields}


def room(id, revision, last=None, **fields):
    return {
        "id": id,
        "revision": revision,
        "hidden": False,
        "folder": 0,
        "kind": "group",
        "user": None,
        "username": f"room{id}",
        "nickname": "",
        "remark": "",
        "activity": id,
        "unread": 0,
        "unread_mention": False,
        "marked_unread": False,
        "pinned": False,
        "last": last,
        **fields,
    }


def page(revision, *messages, reset=False, **fields):
    return {
        "messages": list(messages),
        "revision": revision,
        "reset": reset,
        "has_more": False,
        "has_newer": False,
        "visible_after": 0,
        "hidden": False,
        "first_unread": None,
        "read_positions": [{"user": ME, "message": 0}, {"user": PEER, "message": 0}],
        **fields,
    }


@asynccontextmanager
async def start(binary, folder):
    peer = Peer()
    async with serve(peer.handle, "127.0.0.1", 0) as relay:
        process = await asyncio.create_subprocess_exec(
            binary, folder, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE
        )
        probe = Probe(process)
        peer.url = f"ws://127.0.0.1:{relay.sockets[0].getsockname()[1]}/ws"
        try:
            yield peer, probe
            process.stdin.close()
            out, err = await asyncio.wait_for(process.communicate(), 10)
            assert process.returncode == 0, err.decode()
        finally:
            if process.returncode is None:
                process.kill()


async def login(peer, probe, op="login"):
    probe.do("connect", url=peer.url)
    await probe.next("connected")
    probe.do(op, username="a")
    await probe.next("login", user=ME)


def database(folder):
    (path,) = Path(folder).rglob("tasks.sqlite3")
    return sqlite3.connect(path)


def rows(folder, sql):
    with database(folder) as db:
        return db.execute(sql).fetchall()


def ids(value):
    return [item["id"] for item in value["messages"]]


async def list_rules(binary, folder):
    async with start(binary, folder) as (peer, probe):
        await login(peer, probe)
        first = await peer.expect("sync", since=0)
        await peer.reply(first, peer.list(5, room(11, 5, message(1, 5, 11)), more=True))
        second = await peer.expect("sync", since=5)
        assert rows(folder, "SELECT revision FROM list_cursors") == [(5,)]
        await peer.reply(second, peer.list(20, room(10, 9, message(7, 9), unread=2, pinned=True)))
        update = await probe.next("list", complete=True, folders=["工作"])
        assert [item["id"] for item in update["conversations"]] == [11, 10]
        assert 59000 < update["conversations"][0]["clock_delta"] < 61000

        await peer.event("message", **message(8, 21, mentions=[{"user": ME, "username": "u1"}]))
        change = await probe.next("list", complete=False, synced=False)
        (entry,) = change["conversations"]
        assert (entry["id"], entry["last"], entry["unread"], entry["mention"]) == (10, 8, 3, True), entry
        assert entry["activity"] == 8000
        await peer.event("message", **message(8, 21))
        await peer.quiet()
        assert rows(folder, "SELECT revision FROM list_cursors") == [(20,)]
        assert rows(folder, "SELECT count(*) FROM stored_messages") == [(0,)]

        probe.do("read", conversation=10, message=8)
        await peer.reply(await peer.expect("mark_read", conversation=10, message=8), {"message": 8})
        change = await probe.next("list", synced=False)
        assert change["conversations"][0]["unread"] == 0 and not change["conversations"][0]["mention"]
        await peer.quiet()

        await peer.event("message", **message(3, 22, conversation=99))
        held = await peer.expect("sync", since=20)
        await peer.event("message", **message(12, 24, conversation=11))
        await probe.next("list", synced=False)
        probe.do("sync")
        probe.do("sync")
        await asyncio.sleep(0.1)
        await peer.reply(held, peer.list(23, room(99, 22, message(3, 22, 99)), room(11, 23, message(1, 5, 11), unread=7)))
        update = await probe.next("list", synced=True)
        kept = {item["id"]: item for item in update["conversations"]}[11]
        assert (kept["last"], kept["unread"], kept["activity"]) == (12, 1, 12000), kept
        await peer.sync(23, 24, room(11, 24, message(12, 24, 11), unread=1), removed=[99])
        await probe.next("list", removed=[99])
        await peer.quiet()

        probe.do("sync")
        await peer.fail(await peer.expect("sync", since=24), -32000)
        assert (await probe.next("list"))["code"] == -32000
        probe.do("send", conversation=10, text="own", client=5)
        await peer.reply(
            await peer.expect("send_message", conversation=10, text="own", client_id=5),
            message(13, 25, sender=ME, text="own", client_id=5),
        )
        change = await probe.next("list", synced=False)
        assert (change["conversations"][0]["last"], change["conversations"][0]["unread"]) == (13, 0)
        await probe.next("message")
        began = time.monotonic()
        await peer.quiet(25)
        packet = await asyncio.wait_for(peer.requests.get(), 10)
        assert packet["method"] == "sync" and 28 < time.monotonic() - began < 32
        await peer.reply(packet, peer.list(25))
        await probe.next("list", synced=True)
    print("PASS list paging, live messages, reads, unknown rooms, one follow-up sync, newer live entry kept, quiet sync after 30 s")


async def message_rules(binary, folder):
    async with start(binary, folder) as (peer, probe):
        await login(peer, probe)
        await peer.sync(0, 10, room(10, 10, message(4, 10)), room(11, 10, message(50, 10, 11)))
        await probe.next("list")
        await peer.quiet()

        probe.do("open", conversation=10, tag="first")
        history = [message(1, 1), message(2, 2), message(3, 3, reply=quote(1)), message(4, 10)]
        await peer.reply(await peer.expect("get_messages", conversation=10, since=0), page(10, *history, reset=True))
        first = await probe.next("page", tag="first", local=False, has_more=False)
        assert ids(first) == [1, 2, 3, 4]

        probe.do("open", conversation=10, tag="race")
        assert ids(await probe.next("page", tag="race", local=True)) == [1, 2, 3, 4]
        held = await peer.expect("get_messages", conversation=10, since=10)
        await peer.event("message", **message(5, 13))
        await probe.next("message")
        await peer.event("message_updated", **message(2, 14, text="newer", edited_at=9))
        await peer.event("reaction", conversation=10, message=4, reaction_revision=1, reactions=[{"emoji": "x", "users": [2]}], revision=15)
        await peer.event("read", conversation=10, user=PEER, message=4)
        await asyncio.sleep(0.2)
        assert rows(folder, "SELECT revision FROM message_cursors") == [(10,)]
        await peer.reply(held, page(12, message(2, 12, text="older", edited_at=5)))
        value = await probe.next("page", tag="race", local=False)
        texts = {item["id"]: item for item in value["messages"]}
        assert texts[2]["text"] == "newer" and texts[4]["reactions"] == 1 and ids(value) == [1, 2, 3, 4, 5], value
        assert rows(folder, "SELECT revision FROM message_cursors") == [(12,)]
        while not peer.requests.empty():
            await peer.reply(peer.requests.get_nowait(), peer.list(12))

        await peer.event("message_updated", **message(1, 16, text="edited", edited_at=20))
        await asyncio.sleep(0.1)
        probe.do("open", conversation=10, tag="quote")
        value = await probe.next("page", tag="quote", local=True)
        assert value["messages"][2]["quote"] == "edited" and value["messages"][0]["text"] == "edited"
        assert value["positions"] == {"1": 0, "2": 0}
        await peer.reply(
            await peer.expect("get_messages", conversation=10, since=12), page(17, message(1, 17, text="", deleted=True, edited_at=21), message(3, 17, reply=quote(1)))
        )
        value = await probe.next("page", tag="quote", local=False)
        assert value["messages"][2]["quote_deleted"] and value["messages"][0]["deleted"]

        probe.do("clear", conversation=10, through=3)
        await peer.reply(await peer.expect("clear_history", conversation=10, through=3), {"through": 3})
        await probe.next("clear", through=3)
        assert rows(folder, "SELECT id FROM stored_messages WHERE conversation=10") == [(4,), (5,)]

        probe.do("open", conversation=10, unread=True, tag="reset")
        assert (await probe.next("page", local=True))["first_unread"] == 4
        held = await peer.expect("get_messages", conversation=10, since=17, capture_unread=True)
        await peer.event("message", **message(300, 401))
        await probe.next("message")
        latest = [message(id, id + 100) for id in range(201, 251)]
        await peer.reply(held, page(400, *latest, reset=True, has_more=True, first_unread=201, visible_after=3))
        value = await probe.next("page", local=False, reset=True, has_more=True, first_unread=201)
        assert ids(value) == [*range(201, 251), 300]
        probe.do("older", conversation=10, before=201, tag="older")
        previous = [message(id, id) for id in range(151, 201)]
        await peer.reply(
            await peer.expect("get_messages", conversation=10, before=201), {**page(0, *previous, has_more=True), "revision": None}
        )
        await probe.next("page", tag="older", local=False)
        probe.do("older", conversation=10, before=201, tag="local")
        assert ids(await probe.next("page", tag="local", local=True, has_more=True)) == [*range(151, 201)]
        probe.do("open", conversation=10, message=170, tag="position")
        assert ids(await probe.next("page", tag="position", local=True, has_newer=True)) == [*range(151, 251)]
        await peer.reply(await peer.expect("get_messages", conversation=10, since=400), page(402))
        await probe.next("page", tag="position", local=False)

        probe.do("refresh", conversation=10, after=199, tag="refresh")
        await peer.reply(await peer.expect("get_messages", conversation=10, since=402), page(403, message(301, 403)))
        value = await probe.next("page", tag="refresh")
        assert ids(value) == [200, *range(201, 251), 300, 301] and not value["has_more"]
        probe.do("refresh", conversation=10, after=20, tag="outside")
        await peer.reply(await peer.expect("get_messages", conversation=10, after=20), page(0, message(21, 21)))
        await probe.next("page", tag="outside", local=False)

        await peer.event("message", **message(51, 404, conversation=11))
        await probe.next("message")
        assert rows(folder, "SELECT count(*) FROM stored_messages WHERE conversation=11") == [(0,)]

        while not peer.requests.empty():
            await peer.reply(peer.requests.get_nowait(), peer.list(404))
        probe.do("sync")
        packet = await asyncio.wait_for(peer.requests.get(), 5)
        await peer.reply(
            packet,
            peer.list(410, removed=[11], people=[{"id": 2, "username": "u2", "nickname": "新名", "avatar_revision": 3, "has_avatar": True}]),
        )
        while (await probe.next("list"))["people"] != ["新名"]:
            pass
        assert rows(folder, "SELECT id FROM stored_conversations") == [(10,)]
        assert rows(folder, "SELECT DISTINCT body->>'$.nickname',body->>'$.avatar_revision' FROM stored_messages") == [("新名", 3)]
    print("PASS since pages, live rows newer than a parallel reply, quotes, clear, reset, older pages, positions, removed and renamed people")


async def older_rules(binary, folder):
    async with start(binary, folder) as (peer, probe):
        await login(peer, probe)
        await peer.sync(0, 10, room(10, 10, message(120, 10)))
        await probe.next("list")
        probe.do("open", conversation=10, tag="first")
        latest = [message(id, id - 110) for id in range(111, 121)]
        await peer.reply(await peer.expect("get_messages", conversation=10, since=0), page(10, *latest, reset=True, has_more=True))
        await probe.next("page", tag="first", local=False)
        probe.do("older", conversation=10, before=111, tag="older")
        held = await peer.expect("get_messages", conversation=10, before=111)
        probe.do("open", conversation=10, tag="again")
        await probe.next("page", tag="again", local=True)
        await peer.reply(await peer.expect("get_messages", conversation=10, since=10), page(12, message(110, 12, text="", deleted=True)))
        await probe.next("page", tag="again", local=False)
        await peer.reply(held, {**page(0, message(110, 1, text="撤回前")), "revision": None})
        recalled = message(110, 12, text="", deleted=True)
        await peer.reply(await peer.expect("get_messages", conversation=10, before=111), {**page(0, recalled), "revision": None})
        value = await probe.next("page", tag="older", local=False)
        assert [item["deleted"] for item in value["messages"]] == [True], value
        assert rows(folder, "SELECT body->>'$.text' FROM stored_messages WHERE id=110") == [("",)]
    print("PASS an older page read before a recall is requested again")


async def poll_rules(binary, folder):
    def summary(revision, selection=0):
        return {"revision": revision, "closed": False, "options": [], "participants": revision, "selection": selection}

    async with start(binary, folder) as (peer, probe):
        await login(peer, probe)
        await peer.sync(0, 1, room(10, 1, message(1, 1)))
        probe.do("open", conversation=10)
        poll = message(1, 1, content="poll", poll=summary(1))
        await peer.reply(await peer.expect("get_messages", conversation=10, since=0), page(1, poll, reset=True))
        await probe.next("page")
        probe.do("vote", conversation=10, message=1, choices=2)
        packet = await peer.expect("vote_poll", conversation=10, message=1, choices=2)
        await peer.reply(packet, {"summary": summary(2, 2), "can_close": False, "question": "?", "revision": 2})
        await probe.next("vote")
        await peer.event("poll_updated", conversation=10, message=1, summary=summary(3), revision=3)
        await asyncio.sleep(0.1)
        probe.do("open", conversation=10)
        assert (await probe.next("page", local=True))["messages"][0]["poll"] == [3, 2]
        await peer.expect("get_messages", conversation=10, since=1)
    print("PASS a poll event keeps the stored own vote")


async def reconnect_rules(binary, folder):
    async with start(binary, folder) as (peer, probe):
        await login(peer, probe)
        rooms = [room(id, id, message(id, id, id)) for id in range(10, 14)]
        await peer.sync(0, 20, *rooms)
        await probe.next("list")
        for id in (10, 11, 12):
            probe.do("open", conversation=id, tag=str(id))
            packet = await peer.expect("get_messages", conversation=id, since=0)
            await peer.reply(packet, page(20, message(id, id, id), reset=True, has_more=True))
            await probe.next("page", tag=str(id))
        probe.do("draft", user=ME, conversation=10, text="草稿")
        await probe.next("draft")
        await peer.ws.close()
        await probe.next("disconnected")
        probe.do("open", conversation=10, tag="offline")
        assert ids(await probe.next("page", tag="offline", local=True)) == [10]
        probe.do("older", conversation=10, before=10, tag="end")
        assert (await probe.next("page", tag="end", local=True, has_more=True))["messages"] == []
        probe.do("open", conversation=13, tag="missing")
        assert (await probe.next("page"))["error"] == "Not connected"

        await login(peer, probe, "resume")
        await peer.sync(20, 30, room(12, 28, message(32, 28, 12)), room(13, 29, message(33, 29, 13)), room(10, 30, message(30, 30, 10)))
        update = await probe.next("list", complete=False)
        assert [item["id"] for item in update["conversations"]] == [12, 13, 10]
        seen = []
        for _ in range(2):
            packet = await asyncio.wait_for(peer.requests.get(), 5)
            await asyncio.sleep(0.1)
            assert packet["method"] == "get_messages" and packet["params"]["since"] == 20 and peer.requests.empty(), packet
            id = packet["params"]["conversation"]
            seen.append(id)
            await peer.reply(packet, page(31, message(id + 20, 30, id)))
        assert sorted(seen) == [10, 12]
        await peer.quiet()

        await peer.ws.close()
        await probe.next("disconnected")
        await login(peer, probe, "resume")
        held = await peer.expect("sync", since=30)
        await peer.event("message", **message(39, 39, conversation=11))
        await probe.next("message")
        probe.do("older", conversation=11, before=39, tag="gap")
        missed = [message(id, id, 11) for id in range(12, 39)]
        await peer.reply(await peer.expect("get_messages", conversation=11, before=39), {**page(0, *missed), "revision": None})
        assert ids(await probe.next("page", tag="gap", local=False)) == [*range(12, 39)]
        await peer.reply(held, peer.list(39))
    print("PASS offline pages, older pages from the server until the conversation caught up, deltas after a reconnect, sequential background refresh of changed known rooms")


async def renamed_pin(binary, folder):
    async with start(binary, folder) as (peer, probe):
        await login(peer, probe)
        await peer.sync(0, 10, room(10, 10, message(4, 10), pinned_message=quote(4)), room(11, 9, pinned_message=quote(5, **{"from": 3})))
        await probe.next("list")
        probe.do("sync")
        await peer.sync(10, 11, people=[{"id": PEER, "username": "u2", "nickname": "新名", "avatar_revision": 0, "has_avatar": False}])
        update = await probe.next("list", complete=False, people=["新名"])
        assert [(item["id"], item["pinned"]) for item in update["conversations"]] == [(10, "新名")], update
        stored = "SELECT body->>'$.pinned_message.nickname' FROM stored_conversations ORDER BY id"
        assert rows(folder, stored) == [("新名",), ("n2",)]
    print("PASS a renamed member is renamed in the pinned message")


async def replaced_database(binary, folder):
    async with start(binary, folder) as (peer, probe):
        await login(peer, probe)
        await peer.sync(0, 50, room(10, 50, message(4, 50)), room(11, 50, message(9, 9, 11)))
        await probe.next("list")
        probe.do("open", conversation=10)
        await peer.reply(await peer.expect("get_messages", conversation=10, since=0), page(50, message(4, 50), reset=True))
        await probe.next("page")

        probe.do("open", conversation=10, tag="race")
        await probe.next("page", local=True)
        stale = await peer.expect("get_messages", conversation=10, since=50)
        peer.epoch = "e2"
        probe.do("sync")
        await peer.reply(await peer.expect("sync", since=50), peer.list(60, room(10, 55, message(2, 55))))
        await peer.sync(0, 60, room(10, 55, message(2, 55)))
        update = await probe.next("list", complete=True)
        assert [item["id"] for item in update["conversations"]] == [10]
        await peer.reply(stale, page(60, message(5, 58)))
        await peer.reply(await peer.expect("get_messages", conversation=10, since=0), page(60, message(2, 55), reset=True))
        assert ids(await probe.next("page", tag="race", local=False)) == [2]

        probe.do("sync")
        await peer.sync(60, 30, room(12, 30, message(3, 30, 12)), reset=True)
        update = await probe.next("list", complete=True)
        assert [item["id"] for item in update["conversations"]] == [12]
        assert rows(folder, "SELECT count(*) FROM stored_messages") == [(0,)]
        assert rows(folder, "SELECT epoch,revision FROM list_cursors") == [("e2", 30)]

        probe.do("logout")
        await probe.next("logout")
        for table in ("list_cursors", "stored_conversations", "message_cursors", "stored_messages", "login_credentials"):
            assert rows(folder, f"SELECT count(*) FROM {table}") == [(0,)], table
    print("PASS changed epoch, reset counter, late reply from before a wipe, logout wipes the copies")


async def offline_start(binary, folder):
    peer = Peer()
    async with serve(peer.handle, "127.0.0.1", 0) as relay:
        peer.url = f"ws://127.0.0.1:{relay.sockets[0].getsockname()[1]}/ws"

        @asynccontextmanager
        async def run():
            process = await asyncio.create_subprocess_exec(
                binary, folder, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE
            )
            yield Probe(process)
            process.stdin.close()
            await asyncio.wait_for(process.communicate(), 10)
            assert process.returncode == 0

        async with run() as probe:
            await login(peer, probe)
            await peer.sync(0, 9, room(10, 9, message(4, 9), unread=1))
            await probe.next("list")
            probe.do("open", conversation=10)
            await peer.reply(await peer.expect("get_messages", conversation=10, since=0), page(9, message(4, 9), reset=True))
            await probe.next("page")
            probe.do("draft", user=ME, conversation=10, text="草稿")
            await probe.next("draft")
            await peer.ws.close()
            await probe.next("disconnected")
            probe.do("send", conversation=10, text="later", client=77)
            await probe.next("queued")

        with database(folder) as db:
            for table in ("list_cursors", "stored_conversations", "message_cursors", "stored_messages"):
                db.execute(f"DROP TABLE {table}")
            db.execute("ALTER TABLE login_credentials DROP COLUMN user")
            db.commit()
        async with run() as probe:
            probe.do("saved", url=peer.url, username="a")
            await probe.next("saved", user=0)
            probe.do("connect", url=peer.url)
            await probe.next("connected")
            probe.do("resume", username="a")
            await probe.next("login", user=ME)
            assert peer.log[-1]["method"] != "authenticate"
            packets = [await asyncio.wait_for(peer.requests.get(), 5) for _ in range(2)]
            assert [packet["method"] for packet in packets] == ["sync", "send_message"], packets
            assert packets[1]["params"]["client_id"] == 77
            await peer.reply(packets[0], peer.list(9, room(10, 9, message(4, 9), unread=1)))
            await probe.next("list")
            probe.do("stored", user=ME)
            assert (await probe.next("drafts"))["texts"] == ["草稿"]
            await probe.next("texts", texts=["later"])
            probe.do("open", conversation=10)
            await peer.reply(await peer.expect("get_messages", conversation=10, since=0), page(9, message(4, 9), reset=True))
            await probe.next("page")
        print("PASS a database from the previous version keeps login, outbox and draft")

        async with run() as probe:
            count = len(peer.log)
            probe.do("saved", url=peer.url, username="a")
            await probe.next("saved", user=ME)
            stored = await probe.next("list", complete=True, folders=["工作"])
            assert (stored["conversations"][0]["last"], stored["conversations"][0]["unread"]) == (4, 1)
            assert 59000 < stored["conversations"][0]["clock_delta"] < 61000
            probe.do("open", conversation=10, unread=True)
            value = await probe.next("page", local=True, first_unread=4)
            assert ids(value) == [4]
            assert len(peer.log) == count
            probe.do("connect", url=peer.url)
            await probe.next("connected")
            probe.do("resume", username="a")
            await probe.next("login", user=ME)
            await peer.expect("sync", since=9)
        print("PASS a saved login shows the stored list and messages without a connection")

        del peer.auto["resume_session"]
        peer.requests = asyncio.Queue()
        async with run() as probe:
            probe.do("connect", url=peer.url)
            await probe.next("connected")
            probe.do("resume", username="a")
            await peer.fail(await asyncio.wait_for(peer.requests.get(), 5), -32016)
            assert (await probe.next("login"))["code"] == -32016
        for table in ("list_cursors", "stored_conversations", "message_cursors", "stored_messages", "login_credentials"):
            assert rows(folder, f"SELECT count(*) FROM {table}") == [(0,)], table
        print("PASS a refused saved login removes the copies")


async def main(binary):
    checks = (list_rules, message_rules, older_rules, poll_rules, reconnect_rules, renamed_pin, replaced_database, offline_start)
    chosen = [check for check in checks if len(sys.argv) < 3 or check.__name__ in sys.argv[2:]]
    for check in chosen:
        with tempfile.TemporaryDirectory(prefix="chat-sdk-sync-") as folder:
            await check(binary, folder)


if __name__ == "__main__":
    asyncio.run(main(str(Path(sys.argv[1]).resolve())))
