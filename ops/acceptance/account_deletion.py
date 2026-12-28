import asyncio
import json
from contextlib import AsyncExitStack
from pathlib import Path
import sqlite3
import sys
import tempfile

from websockets.asyncio.client import connect
from websockets.exceptions import ConnectionClosed

from desktop import Desktop, until
from fixture import Client, fixture

DELETED = -32022
PASSWORD = -32017
INVALID = -32602
NICKNAME = "已注销用户"


def read(db, sql, *params):
    with sqlite3.connect(db) as conn:
        return conn.execute(sql, params).fetchall()


def count(db, table, where, user):
    return read(db, f"SELECT count(*) FROM {table} WHERE {where}", *([user] * where.count("?")))[0][0]


async def drain(client):
    methods = [e.get("method") for e in client.events]
    try:
        while True:
            message = await asyncio.wait_for(client.ws.recv(), 10)
            methods.append(json.loads(message).get("method"))
    except ConnectionClosed:
        return methods


async def account(stack, url, name, device):
    client = Client(await stack.enter_async_context(connect(url)))
    await client.ok("register", username=name, password="pass")
    result = await client.ok("authenticate", username=name, password="pass", device_secret=device * 64)
    assert result["authenticated"], result
    return client, result


async def befriend(left, right, right_id, left_id):
    await left.ok("send_friend_request", user=right_id)
    await right.ok("respond_friend_request", user=left_id, accept=True)


async def members(client, group):
    return {m["id"]: m["role"] for m in (await client.ok("get_members", conversation=group))["members"]}


async def server_acceptance(db, login, a, b, url):
    async with AsyncExitStack() as stack:
        v, first = await account(stack, url, "victim", "c")
        victim = first["user"]
        d, _ = await account(stack, url, "dora", "d")
        await befriend(v, a, 1, victim)
        await befriend(v, b, 2, victim)
        await d.ok("send_friend_request", user=victim)
        await v.ok("create_friend_group", name="旧分组")
        await v.ok("move_friend", user=1, group="旧分组")
        await v.ok("create_conversation_folder", name="旧文件夹")

        admin_group = (await v.ok("create_group", title="有管理员", members=[1, 2]))["conversation"]
        await v.ok("set_group_admin", conversation=admin_group, user=2, admin=True)
        plain_group = (await v.ok("create_group", title="无管理员", members=[2]))["conversation"]
        await v.ok("invite_group_members", conversation=plain_group, members=[1])
        lonely_group = (await v.ok("create_group", title="独自一人", members=[1]))["conversation"]
        await a.ok("leave_group", conversation=lonely_group)
        member_group = (await a.ok("create_group", title="普通成员", members=[victim]))["conversation"]
        pending_group = (await a.ok("create_group", title="待审批", members=[2]))["conversation"]
        await a.ok("set_group_join_approval", conversation=pending_group, required=True)
        token = (await a.ok("create_group_invite", conversation=pending_group))["token"]
        await v.ok("join_group", token=token)
        assert len((await a.ok("get_group_join_requests", conversation=pending_group))["requests"]) == 1

        history = (await v.ok("send_message", conversation=admin_group, text="群内历史", client_id=11))["id"]
        await a.ok("send_message", conversation=admin_group, text="回复", client_id=12, reply_to=history)
        direct = (await v.ok("open_direct_conversation", user=1))["conversation"]
        private = (await v.ok("send_message", conversation=direct, text="私聊历史", client_id=13))["id"]
        own = (await a.ok("send_message", conversation=direct, text="注销前的回复", client_id=14))["id"]
        await v.ok("set_message_reaction", conversation=admin_group, message=history, emoji="👍")
        await v.ok("set_draft", conversation=direct, text="草稿", edited=1)
        await v.ok("set_message_bookmark", message=history, bookmarked=True)

        other = Client(await stack.enter_async_context(connect(url)))
        assert (await other.ok("authenticate", username="victim", password="pass", device_secret="e" * 64))["authenticated"]

        for params in (dict(), dict(password=""), dict(password="a\0b"), dict(password=1), dict(password="pass", extra=1)):
            assert (await v.ask("delete_account", **params))["error"]["code"] == INVALID, params
        wrong = await v.ask("delete_account", password="wrong")
        assert wrong["error"]["code"] == PASSWORD and wrong["error"]["message"] == "Current password is incorrect", wrong
        assert read(db, "SELECT username,deleted_at FROM users WHERE id=?", victim) == [("victim", None)]
        assert len((await v.ok("get_contacts"))["users"]) >= 2

        a.events.clear()
        assert (await v.ok("delete_account", password="pass")) == {"deleted": True}
        assert "login_session_revoked" in await drain(v)
        assert "login_session_revoked" in await drain(other)

        row = read(db, "SELECT username,nickname,signature,password_hash,deleted_at IS NOT NULL FROM users WHERE id=?", victim)
        assert row == [(f"@deleted:{victim}", NICKNAME, "", "*" * 60, 1)], row
        for table, where in (
            ("login_sessions", "user_id=?"),
            ("contacts", "owner_id=? OR contact_id=?"),
            ("friend_requests", "requester_id=? OR recipient_id=?"),
            ("friend_groups", "owner_id=?"),
            ("conversation_folders", "owner_id=?"),
            ("conversation_drafts", "user_id=?"),
            ("message_bookmarks", "user_id=?"),
            ("group_join_requests", "user_id=?"),
            ("user_avatars", "user_id=?"),
        ):
            assert count(db, table, where, victim) == 0, table
        assert count(db, "message_reactions", "user_id=?", victim) == 1

        fresh = Client(await stack.enter_async_context(connect(url)))
        assert not (await fresh.ok("authenticate", username="victim", password="pass"))["authenticated"]
        assert not (await fresh.ok("authenticate", username=f"@deleted:{victim}", password="pass"))["authenticated"]
        resumed = await fresh.ask("resume_session", token=first["token"], device_secret="c" * 64)
        assert resumed["error"]["code"] == -32016, resumed
        reborn = (await fresh.ok("register", username="victim", password="pass"))["user"]
        assert reborn != victim
        assert (await fresh.ok("authenticate", username="victim", password="pass"))["user"] == reborn
        assert (await fresh.ok("get_contacts"))["users"] == []
        assert (await fresh.ok("get_conversations"))["conversations"] == []
        assert (await fresh.ok("get_drafts"))["drafts"] == []
        assert (await fresh.ok("get_friend_requests")) == {"incoming": [], "outgoing": []}

        assert await members(a, admin_group) == {1: "member", 2: "owner"}
        assert await members(a, plain_group) == {1: "member", 2: "owner"}
        assert count(db, "conversations", "id=?", lonely_group) == 0
        assert await members(a, member_group) == {1: "owner"}
        assert (await a.ok("get_group_join_requests", conversation=pending_group))["requests"] == []

        page = (await a.ok("get_messages", conversation=admin_group))["messages"]
        mine = [m for m in page if m["id"] == history]
        assert mine and mine[0]["nickname"] == NICKNAME and mine[0]["from"] == victim, page
        reply = [m for m in page if m.get("reply") and m["reply"]["id"] == history]
        assert reply and reply[0]["reply"]["nickname"] == NICKNAME, page

        listed = {c["id"]: c for c in (await a.ok("get_conversations"))["conversations"]}
        assert direct in listed and listed[direct]["nickname"] == NICKNAME, listed.get(direct)
        assert [m["id"] for m in (await a.ok("get_messages", conversation=direct))["messages"]] == [private, own]
        for method, params in (
            ("edit_message", dict(conversation=direct, message=own, text="注销后编辑")),
            ("send_message", dict(conversation=direct, text="还在吗", client_id=21)),
            ("set_message_reaction", dict(conversation=direct, message=private, emoji="👍")),
            ("send_friend_request", dict(user=victim)),
            ("open_direct_conversation", dict(user=victim)),
            ("invite_group_members", dict(conversation=member_group, members=[victim])),
            ("block_user", dict(user=victim)),
        ):
            failed = await a.ask(method, **params)
            assert failed.get("error") == {"code": DELETED, "message": "Account deleted"}, (method, failed)
        page = (await a.ok("get_messages", conversation=direct))["messages"]
        assert next(m["text"] for m in page if m["id"] == own) == "注销前的回复"
        await a.ok("delete_message", conversation=direct, message=own)
        assert (await a.ok("list_blocked_users"))["users"] == []
        assert (await a.ok("unblock_user", user=victim)) == {"changed": False}
        assert victim not in [u["id"] for u in (await a.ok("search_users", query="victim"))["users"]]
        assert [u["id"] for u in (await a.ok("search_users", query="victim"))["users"]] == [reborn]
        assert victim not in [u["id"] for u in (await a.ok("search_users", query=NICKNAME))["users"]]
        profile = await a.ok("get_user_profile", user=victim)
        assert profile["nickname"] == NICKNAME and profile["signature"] == "", profile


async def desktop_acceptance(probe, url, a, db):
    async with AsyncExitStack() as stack:
        w, result = await account(stack, url, "walter", "f")
        user = result["user"]
        await befriend(w, a, 1, user)
    with tempfile.TemporaryDirectory(prefix="chat-account-deletion-") as directory:
        root = Path(directory)
        ui = Desktop()
        await ui.start(probe, root, url, user="walter", user_id=user)
        try:
            await ui.wait("devices", lambda r: r.get("rows"), open=True)
            shown = await ui.wait("account_deletion", lambda r: r["visible"], open=True)
            for phrase in ("无法恢复", "好友、群聊、收藏和草稿将被删除", "转让给其他成员", "已注销用户"):
                assert phrase in shown["warning"], shown
            await ui.call("account_deletion", password="wrong")
            failed = await ui.wait("account_deletion", lambda r: r["status"])
            assert failed["visible"] and failed["status"] == "当前密码不正确", failed
            assert read(db, "SELECT deleted_at FROM users WHERE id=?", user) == [(None,)]
            await ui.call("account_deletion", password="pass")
            state = await ui.wait("login_state", lambda r: r["user"] == 0 and r["status"])
            assert state["status"] == "账号已注销", state
            assert read(db, "SELECT deleted_at IS NOT NULL FROM users WHERE id=?", user) == [(1,)]
        finally:
            await ui.stop()
        restarted = Desktop()
        await restarted.launch(probe, root, url)
        try:
            await asyncio.sleep(2)
            state = await restarted.call("login_state")
            assert state["user"] == 0 and not state["connectionText"], state
        finally:
            await restarted.stop()


async def main(probe):
    async with fixture() as (db, login, a, b, direct, pid):
        host, port = a.ws.remote_address[:2]
        url = f"ws://{host}:{port}/ws"
        await server_acceptance(db, login, a, b, url)
        if probe:
            await desktop_acceptance(probe, url, a, db)
    print(
        "PASS account deletion verifies the password, scrubs the profile, revokes every session, hands groups over, "
        "keeps history as 已注销用户, denies editing, allows retraction and frees the username"
        + (" and returns the desktop to the login page" if probe else ""),
        flush=True,
    )


asyncio.run(main(sys.argv[1] if len(sys.argv) > 1 else None))
