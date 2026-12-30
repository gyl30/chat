import asyncio
import json
from pathlib import Path
import tempfile

from fixture import Client, connect, database, fixture
from group_profiles import png, prepare_avatar
from isolated import chat


class Follower:
    def __init__(self, client):
        self.client = client
        self.cursor = 0

    async def delta(self):
        reply = await self.client.ok("sync", since=self.cursor)
        assert not reply["more"] and not reply["reset"], reply
        assert reply["revision"] >= self.cursor
        self.cursor = reply["revision"]
        return reply


async def check_changes(login, a, b, direct):
    c = await login("c", "c", True)
    group = (await a.ok("create_group", title="群", members=[2]))["conversation"]
    clients = dict(a=a, b=b, c=c)
    followers = {name: Follower(client) for name, client in clients.items()}
    first = await followers["a"].delta()
    assert {direct, group} <= {entry["id"] for entry in first["conversations"]} and first["people"] == []
    for name in ("b", "c"):
        await followers[name].delta()
    sequence = iter(range(1, 1000))

    async def expect(action, **changed):
        result = await action
        replies = {name: await follower.delta() for name, follower in followers.items()}
        for name, reply in replies.items():
            wanted = changed.get(name, [])
            assert sorted(entry["id"] for entry in reply["conversations"]) == sorted(wanted), (name, wanted, reply)
            assert reply["removed"] == changed.get(f"{name}_removed", []), (name, reply)
            assert [person["id"] for person in reply["people"]] == changed.get(f"{name}_people", []), (name, reply)
        return result, replies

    def send(client, room, text="内容", **extra):
        return client.ok("send_message", conversation=room, text=text, client_id=next(sequence), **extra)

    both = dict(a=[group], b=[group])
    message, replies = await expect(send(a, group, "长" * 300), **both)
    entry, = replies["b"]["conversations"]
    assert entry["unread"] == 1 and entry["last"]["revision"] == message["revision"]
    assert entry["last"]["text"] == "长" * 256 and not entry["hidden"]
    await expect(send(b, direct), a=[direct], b=[direct])
    ident = message["id"]
    await expect(a.ok("edit_message", conversation=group, message=ident, text="改过"), **both)
    await expect(b.ok("set_message_reaction", conversation=group, message=ident, emoji="👍"), **both)
    await expect(b.ok("mark_read", conversation=group, message=ident), b=[group])
    await expect(b.ok("mark_read", conversation=group, message=ident))
    await expect(a.ok("pin_group_message", conversation=group, message=ident), **both)
    await expect(a.ok("delete_message", conversation=group, message=ident), **both)
    await expect(b.ok("set_conversation_pinned", conversation=group, pinned=True), b=[group])
    await expect(b.ok("set_notification_level", conversation=group, level=2, until=0), b=[group])
    await expect(b.ok("set_unread_mark", conversation=group, marked=True), b=[group])
    _, replies = await expect(b.ok("hide_conversation", conversation=direct), b=[direct])
    assert replies["b"]["conversations"][0]["hidden"]
    assert direct not in [entry["id"] for entry in await b.conversations()]
    await expect(b.ok("clear_history", conversation=group, through=ident), b=[group])
    _, replies = await expect(b.ok("create_conversation_folder", name="夹"))
    folder = replies["b"]["folders"][0]["id"]
    assert replies["b"]["folders"] == [dict(id=folder, name="夹")] and replies["a"]["folders"] == []
    _, replies = await expect(b.ok("move_conversation_to_folder", conversation=group, folder=folder), b=[group])
    assert replies["b"]["conversations"][0]["folder"] == folder
    _, replies = await expect(b.ok("delete_conversation_folder", folder=folder), b=[group])
    assert replies["b"]["folders"] == [] and replies["b"]["conversations"][0]["folder"] == 0
    for method, params in (
        ("rename_group", dict(title="新群名")),
        ("set_group_announcement", dict(text="公告")),
        ("set_group_description", dict(text="介绍")),
        ("set_group_mute", dict(muted=True)),
        ("set_group_mute", dict(muted=False)),
        ("set_group_join_approval", dict(required=True)),
    ):
        await expect(a.ok(method, conversation=group, **params), **both)
    await expect(a.ok("set_group_member_mute", conversation=group, user=2, seconds=60), b=[group])
    await expect(a.ok("set_group_member_mute", conversation=group, user=2, seconds=0), b=[group])
    await expect(a.ok("set_group_admin", conversation=group, user=2, admin=True), b=[group])
    token = (await a.ok("create_group_invite", conversation=group))["token"]
    for follower in followers.values():
        await follower.delta()
    _, replies = await expect(c.ok("join_group", token=token), **both)
    assert replies["a"]["conversations"][0]["join_requests"] == 1
    everyone = dict(both, c=[group])
    await expect(a.ok("respond_group_join_request", conversation=group, user=3, accept=True), **everyone)
    _, replies = await expect(a.ok("remove_group_member", conversation=group, user=3), **both, c_removed=[group])
    assert replies["a"]["conversations"][0]["member_count"] == 2
    await expect(c.ok("set_user_profile", nickname="已离开", signature=""), a_people=[3], b_people=[3])
    await expect(a.ok("transfer_group_owner", conversation=group, user=2), **both)
    print("PASS every change reaches exactly the affected users", flush=True)

    _, replies = await expect(
        b.ok("set_user_profile", nickname="新昵称", signature=""), a=[direct], b=[], a_people=[2], b_people=[2]
    )
    assert replies["a"]["people"][0]["nickname"] == replies["a"]["conversations"][0]["nickname"] == "新昵称"
    upload = await prepare_avatar(b, png((1, 2, 3)))
    for follower in followers.values():
        await follower.delta()
    _, replies = await expect(b.ok("finish_avatar_upload", upload=upload), a=[direct], a_people=[2], b_people=[2])
    assert replies["a"]["people"][0]["has_avatar"] and replies["a"]["conversations"][0]["has_avatar"]
    await expect(a.ok("set_friend_remark", user=2, remark="备注"), a=[direct])
    await a.ok("remove_contact", user=2)
    reply = await followers["a"].delta()
    assert reply["removed"] == [direct] and not reply["conversations"], reply
    await followers["b"].delta()
    await b.ok("dissolve_group", conversation=group)
    for name in ("a", "b"):
        reply = await followers[name].delta()
        assert reply["removed"] == [group] and not reply["conversations"], (name, reply)
    print("PASS people, remarks, avatars, removed contacts and dissolved groups", flush=True)


async def check_paging(db, login):
    a = await login("p", "d", True)
    expected = set()
    with database(db) as conn:
        conn.execute("PRAGMA foreign_keys=ON")
        user, = conn.execute("SELECT id FROM users WHERE username='p'").fetchone()
        for index in range(450):
            room = conn.execute(
                "INSERT INTO conversations(kind,title,owner_id,activity) VALUES('group',?,?,?)", (f"组{index}", user, index + 1)
            ).lastrowid
            conn.execute("INSERT INTO conversation_members(conversation_id,user_id) VALUES(?,?)", (room, user))
            expected.add(room)
    pages = []
    since, more = 0, True
    while more:
        page = await a.ok("sync", since=since)
        assert page["revision"] > since
        revisions = [entry["revision"] for entry in page["conversations"]]
        assert all(since < revision <= page["revision"] for revision in revisions)
        pages.append([entry["id"] for entry in page["conversations"]])
        since, more = page["revision"], page["more"]
    assert [len(page) for page in pages] == [200, 200, 50], [len(page) for page in pages]
    assert {room for page in pages for room in page} == expected
    assert not (await a.ok("sync", since=since))["conversations"]
    reply = await a.ok("sync", since=since + 1000)
    assert reply["reset"] and reply["more"] and len(reply["conversations"]) == 200
    for params in (dict(), dict(since=-1), dict(since="1"), dict(since=0, before=1)):
        assert (await a.ask("sync", **params))["error"]["code"] == -32602, params
    assert (await a.ask("get_conversations"))["error"]["code"] == -32601
    print("PASS pages of 200, reset beyond the counter and refused parameters", flush=True)


async def check_messages(a, b, direct):
    async def since(revision):
        return await b.ok("get_messages", conversation=direct, since=revision)

    def ids(page):
        return [message["id"] for message in page["messages"]]

    async def event(method):
        while True:
            found = [e["params"] for e in b.events if e.get("method") == method]
            b.events.clear()
            if found:
                return found[-1]
            b.events.append(json.loads(await asyncio.wait_for(b.ws.recv(), 5)))

    sent = [
        (await a.ok("send_message", conversation=direct, text=f"第 {index} 条", client_id=5000 + index))["id"] for index in range(60)
    ]
    first = await since(0)
    assert first["reset"] and first["has_more"] and ids(first) == sent[-50:]
    cursor = first["revision"]
    idle = await since(cursor)
    assert not idle["reset"] and not idle["has_more"] and idle["messages"] == [] and idle["revision"] == cursor
    await b.ok("sync", since=0)
    b.events.clear()
    poll = await a.ok("create_group", title="投票", members=[2])
    vote = await a.ok("send_message", **poll, text="问", client_id=6000, poll_options=["甲", "乙"])
    assert (await event("message"))["revision"] == vote["revision"]
    for method, params, name in (
        ("edit_message", dict(conversation=direct, message=sent[0], text="改过"), "message_updated"),
        ("set_message_reaction", dict(conversation=direct, message=sent[1], emoji="🎉"), "reaction"),
        ("delete_message", dict(conversation=direct, message=sent[2]), "message_updated"),
        ("send_message", dict(conversation=direct, text="新消息", client_id=6001), "message"),
        ("vote_poll", dict(**poll, message=vote["id"], choices=1), "poll_updated"),
        ("close_poll", dict(**poll, message=vote["id"]), "poll_updated"),
    ):
        reply = await a.ok(method, **params)
        live = await event(name)
        assert live["revision"] == reply["revision"], (method, live, reply)
        page = await b.ok("get_messages", conversation=params["conversation"], since=reply["revision"] - 1)
        message, = page["messages"]
        assert message["revision"] == reply["revision"] and not page["reset"], (method, message)
    changed = await since(cursor)
    assert not changed["reset"] and ids(changed) == [*sent[:3], ids(changed)[-1]]
    assert changed["messages"][2]["deleted"] and changed["messages"][0]["text"] == "改过"
    found = (await b.ok("search_messages", conversation=direct, query="改过"))["messages"]
    assert found == changed["messages"][:1]
    for index in range(96):
        await a.ok("send_message", conversation=direct, text="补", client_id=7000 + index)
    assert len((await since(cursor))["messages"]) == 100
    await a.ok("send_message", conversation=direct, text="补", client_id=7100)
    full = await since(cursor)
    assert full["reset"] and full["has_more"] and len(full["messages"]) == 50
    ahead = await since(full["revision"] + 1000)
    assert ahead["reset"] and ids(ahead) == ids(full)
    await b.ok("clear_history", conversation=direct, through=ids(full)[-2])
    assert ids(await since(cursor)) == ids(full)[-1:]
    for extra in (dict(before=5), dict(after=5), dict(around=5), dict(category="all"), dict(limit=5), dict(query="x")):
        reply = await b.ask("get_messages", conversation=direct, since=1, **extra)
        assert reply["error"]["code"] == -32602, (extra, reply)
    assert (await b.ask("get_messages", conversation=direct, since=-1))["error"]["code"] == -32602
    print("PASS message deltas, reset over 100 changes, live revisions equal later reads", flush=True)


async def check_epoch(root):
    storage = dict(
        CHAT_S3_ENDPOINT="127.0.0.1:1",
        CHAT_S3_BUCKET="isolated",
        CHAT_S3_ACCESS_KEY="local",
        CHAT_S3_SECRET_KEY="local",
        CHAT_S3_HTTPS="0",
    )
    epochs = []
    for name, register in (("one", True), ("one", False), ("two", True)):
        with chat(root / name, storage) as url:
            async with connect(url) as ws:
                client = Client(ws)
                if register:
                    await client.ok("register", username="a", password="pass")
                await client.ok("authenticate", username="a", password="pass", device_secret="a" * 64)
                epochs.append((await client.ok("sync", since=0))["epoch"])
    assert epochs[0] == epochs[1] != epochs[2] and all(epochs), epochs
    print("PASS the epoch identifies the database", flush=True)


async def main():
    async with fixture() as (db, login, a, b, direct, _):
        await check_messages(a, b, direct)
        await check_changes(login, a, b, direct)
        await check_paging(db, login)
    with tempfile.TemporaryDirectory(prefix="chat-sync-") as directory:
        await check_epoch(Path(directory))


if __name__ == "__main__":
    asyncio.run(main())
