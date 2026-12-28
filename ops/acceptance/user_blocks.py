import asyncio
import hashlib
from pathlib import Path
import sys
import tempfile

from desktop import Desktop
from fixture import fixture

BLOCKED_BY_PEER = -32020
PEER_BLOCKED = -32021
INVALID = -32602


def drain(client, method):
    found = [e["params"] for e in client.events if e.get("method") == method]
    client.events[:] = [e for e in client.events if e.get("method") != method]
    return found


async def refused(client, code, method, **params):
    response = await client.ask(method, **params)
    assert "error" in response and response["error"]["code"] == code, (method, params, response)
    return response["error"]


async def befriend(requester, recipient, recipient_id):
    await requester.ok("send_friend_request", user=recipient_id)
    await recipient.ok("respond_friend_request", user=requester.uid, accept=True)


async def attachment(client, conversation, client_id):
    data = b"blocked attachment"
    return await client.ask(
        "begin_attachment",
        conversation=conversation,
        client_id=client_id,
        filename="blocked.bin",
        media_type="application/octet-stream",
        size=len(data),
        checksum=hashlib.sha256(data).hexdigest(),
    )


async def invalid_params(a):
    for params in (dict(user=1), dict(user=0), dict(user=-3), dict(), dict(user=2, extra=1)):
        await refused(a, INVALID, "block_user", **params)
        await refused(a, INVALID, "unblock_user", **params)
    missing = await refused(a, -32005, "block_user", user=999)
    assert missing["message"] == "User not found", missing
    assert (await a.ok("list_blocked_users"))["users"] == []
    print("PASS blocking rejects self, invalid and unknown users", flush=True)


async def sending_rules(a, b, direct, earlier, own):
    sent = await refused(b, BLOCKED_BY_PEER, "send_message", conversation=direct, text="被拒收", client_id=101)
    assert sent["message"] == "Blocked by peer", sent
    sent = await refused(a, PEER_BLOCKED, "send_message", conversation=direct, text="已拉黑", client_id=102)
    assert sent["message"] == "Peer blocked", sent
    await refused(b, BLOCKED_BY_PEER, "send_message", conversation=direct, client_id=103, forward=earlier)
    await refused(a, PEER_BLOCKED, "send_message", conversation=direct, client_id=104, forward=earlier)
    await refused(b, BLOCKED_BY_PEER, "send_message", conversation=direct, client_id=105, bundle=[earlier, own])
    for client, code, cid in ((b, BLOCKED_BY_PEER, 106), (a, PEER_BLOCKED, 107)):
        response = await attachment(client, direct, cid)
        assert response.get("error", {}).get("code") == code, response
    print("PASS blocked direct chats refuse text, forwards, bundles and attachments in both directions", flush=True)

    edited = await b.ok("edit_message", conversation=direct, message=own, text="拉黑后编辑")
    assert edited["text"] == "拉黑后编辑", edited
    await b.ok("set_message_reaction", conversation=direct, message=earlier, emoji="👍")
    await a.ok("set_message_reaction", conversation=direct, message=own, emoji="❤️")
    await a.ok("mark_read", conversation=direct, message=own)
    assert (await b.ok("open_direct_conversation", user=1))["conversation"] == direct
    assert (await a.ok("open_direct_conversation", user=2))["conversation"] == direct
    deleted = await b.ok("delete_message", conversation=direct, message=own)
    assert deleted["deleted"], deleted
    print("PASS edits, recalls, reactions, read marks and opening the chat still work", flush=True)

    a.events.clear()
    typing = await b.ask("set_typing", conversation=direct, typing=True)
    assert "error" in typing or not typing["result"]["realtime"], typing
    await a.ok("get_drafts")
    assert drain(a, "typing") == [], a.events
    print("PASS typing is not relayed through a blocked chat", flush=True)


async def friend_rules(a, c):
    await refused(c, BLOCKED_BY_PEER, "send_friend_request", user=1)
    await refused(a, PEER_BLOCKED, "send_friend_request", user=3)
    assert (await a.ok("get_friend_requests")) == dict(incoming=[], outgoing=[])
    assert (await c.ok("get_friend_requests")) == dict(incoming=[], outgoing=[])
    print("PASS blocking drops pending requests and refuses new ones both ways", flush=True)


async def group_rules(a, b, d):
    await refused(b, BLOCKED_BY_PEER, "create_group", title="拉 a 进群", members=[1, 4])
    await refused(a, PEER_BLOCKED, "create_group", title="拉 b 进群", members=[2, 4])
    from_b = (await b.ok("create_group", title="b 的群", members=[4]))["conversation"]
    await refused(b, BLOCKED_BY_PEER, "invite_group_members", conversation=from_b, members=[1])
    from_a = (await a.ok("create_group", title="a 的群", members=[4]))["conversation"]
    await refused(a, PEER_BLOCKED, "invite_group_members", conversation=from_a, members=[2])
    members = {m["id"] for m in (await d.ok("get_members", conversation=from_a))["members"]}
    assert members == {1, 4}, members
    token = (await a.ok("create_group_invite", conversation=from_a))["token"]
    await b.ok("join_group", token=token)
    members = {m["id"] for m in (await a.ok("get_members", conversation=from_a))["members"]}
    assert members == {1, 2, 4}, members
    await a.ok("send_message", conversation=from_a, text="群里照常", client_id=201)
    await b.ok("send_message", conversation=from_a, text="群里也能说", client_id=202)
    print("PASS group creation and invitations refuse blocked pairs while invite links and group chat still work", flush=True)


async def desktop(probe, url, a2, direct):
    with tempfile.TemporaryDirectory(prefix="chat-blocks-") as directory:
        ui = Desktop()
        await ui.start(probe, Path(directory), url)
        try:
            await ui.wait("select", lambda r: r["ok"], conv=direct)
            await ui.wait("state", lambda r: r["enabled"] and r["speech"] == "")
            await ui.wait("blocks", lambda r: r.get("button") == "拉黑" and r["buttonEnabled"], profileUser=2, name="b")
            await ui.call("blocks", click=True)
            await ui.wait("confirm", lambda r: r["open"])
            await ui.wait("blocks", lambda r: r["blocked"] == [2] and r.get("button") == "取消拉黑")
            await ui.call("blocks", closeProfile=True)
            state = await ui.wait("state", lambda r: not r["enabled"])
            assert "已拉黑对方" in state["speech"] and not state["sendEnabled"], state
            assert [u["id"] for u in (await a2.ok("list_blocked_users"))["users"]] == [2]
            print("PASS desktop profile blocks the peer and disables the composer", flush=True)

            await a2.ok("unblock_user", user=2)
            await ui.wait("blocks", lambda r: r["blocked"] == [])
            state = await ui.wait("state", lambda r: r["enabled"] and r["speech"] == "")
            print("PASS another device unblocking restores the desktop composer", flush=True)

            await a2.ok("block_user", user=2)
            await ui.wait("state", lambda r: not r["enabled"])
            await ui.call("blocks", blacklist=True)
            await ui.wait("blocks", lambda r: r.get("rows") == ["b"])
            await ui.call("blocks", unblockRow=0)
            confirmed = await ui.wait("blocks", lambda r: "confirmed" in r, acceptConfirm=True)
            assert "取消拉黑 b" in confirmed["confirmed"], confirmed
            empty = await ui.wait("blocks", lambda r: r.get("rows") == [] and "黑名单为空" in r.get("emptyText", ""))
            assert empty["blocked"] == [], empty
            assert (await a2.ok("list_blocked_users"))["users"] == []
            await ui.call("blocks", closeBlacklist=True)
            await ui.wait("state", lambda r: r["enabled"])
            print("PASS blacklist settings list follows remote changes, unblocks and shows the empty state", flush=True)
        finally:
            await ui.stop()


async def main(probe):
    async with fixture() as (db, login, a, b, direct, pid):
        a.uid, b.uid = 1, 2
        c = await login("c", "c", True)
        d = await login("d", "d", True)
        c.uid, d.uid = 3, 4
        a2 = await login("a", "e")
        a2.uid = 1
        await befriend(d, a, 1)
        await befriend(d, b, 2)
        await c.ok("send_friend_request", user=1)

        await invalid_params(a)
        earlier = (await a.ok("send_message", conversation=direct, text="拉黑前", client_id=1))["id"]
        own = (await b.ok("send_message", conversation=direct, text="b 的旧消息", client_id=2))["id"]

        pending = await a2.ok("get_friend_requests")
        assert [item["user"]["id"] for item in pending["incoming"]] == [3]
        a2.events.clear()
        assert (await a.ok("block_user", user=2)) == dict(changed=True)
        assert (await a.ok("block_user", user=2)) == dict(changed=False)
        assert (await a.ok("block_user", user=3)) == dict(changed=True)
        await a2.ok("get_drafts")
        updates = [e["method"] for e in a2.events if e["method"] in {"blocks_changed", "friendship"}]
        assert updates == ["blocks_changed", "blocks_changed", "friendship"], updates
        notices = drain(a2, "blocks_changed")
        assert [(n["user"]["id"], n["blocked"]) for n in notices] == [(2, True), (3, True)], notices
        assert set(notices[0]["user"]) == {"id", "username", "avatar_revision", "has_avatar", "nickname"}, notices
        listed = (await a2.ok("list_blocked_users"))["users"]
        assert [u["id"] for u in listed] == [3, 2] and listed[1]["username"] == "b", listed
        assert (await b.ok("list_blocked_users"))["users"] == []
        contacts = {u["id"] for u in (await a.ok("get_contacts"))["users"]}
        assert 2 in contacts, "blocking keeps the friendship"
        print("PASS block state is idempotent, listed and pushed to every session of the owner", flush=True)

        await sending_rules(a, b, direct, earlier, own)
        await friend_rules(a, c)
        await group_rules(a, b, d)

        a2.events.clear()
        assert (await a.ok("unblock_user", user=2)) == dict(changed=True)
        assert (await a.ok("unblock_user", user=2)) == dict(changed=False)
        await a2.ok("get_drafts")
        assert [(n["user"]["id"], n["blocked"]) for n in drain(a2, "blocks_changed")] == [(2, False)]
        await b.ok("send_message", conversation=direct, text="恢复了", client_id=301)
        await a.ok("send_message", conversation=direct, text="收到", client_id=302)
        await b.ok("create_group", title="恢复建群", members=[1])
        a.events.clear()
        await b.ok("set_typing", conversation=direct, typing=True)

        async def typed():
            for _ in range(100):
                await a.ok("get_drafts")
                if drain(a, "typing"):
                    return True
                await asyncio.sleep(0.02)
            return False

        assert await typed(), "typing resumes after unblocking"
        assert (await a.ok("unblock_user", user=3)) == dict(changed=True)
        await c.ok("send_friend_request", user=1)
        print("PASS unblocking restores messages, typing, groups and friend requests", flush=True)

        if probe:
            host, port = a.ws.remote_address[:2]
            await desktop(probe, f"ws://{host}:{port}/ws", a2, direct)
    print("PASS user blocks", flush=True)


asyncio.run(main(sys.argv[1] if len(sys.argv) > 1 else None))
