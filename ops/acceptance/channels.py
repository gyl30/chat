import asyncio
import sqlite3

from fixture import fixture


async def denied(client, method, code, **params):
    response = await client.ask(method, **params)
    assert response.get("error", {}).get("code") == code, (method, response)


async def directory(user):
    ids = []
    for index in range(21):
        created = await user.ok("create_channel", title=f"News %_ {index}")
        ids.append(created["conversation"])
    first = await user.ok("list_channels", query="nEWs %_")
    assert first["next"] == ids[1]
    assert [r["conversation"] for r in first["channels"]] == ids[:0:-1]
    last = await user.ok("list_channels", query="news %_", before=first["next"])
    assert last["next"] == 0
    assert [r["conversation"] for r in last["channels"]] == ids[:1]
    await denied(user, "list_channels", -32602, before=0)
    await denied(user, "list_channels", -32602, query=None)
    await denied(user, "create_channel", -32602, title="  ")
    await denied(user, "create_channel", -32602, title="文" * 86)


async def check_read_only(reader, room, original, later):
    for cid, payload in enumerate((
        dict(text="发言"),
        dict(text="回复", reply_to=original),
        dict(forward=original),
        dict(bundle=[original, later]),
        dict(text="投票", poll_options=["甲", "乙"]),
    ), start=101):
        await denied(reader, "send_message", -32006, conversation=room, client_id=cid, **payload)
    upload = dict(conversation=room, size=10, checksum="1" * 64)
    await denied(reader, "begin_attachment", -32006, client_id=201, filename="a.txt",
                 media_type="application/octet-stream", **upload)
    await denied(reader, "begin_attachment", -32006, client_id=202, filename="a.m4a",
                 media_type="audio/mp4", voice=dict(duration_ms=1000, waveform="10"), **upload)
    for method, params in (
        ("edit_message", dict(message=original, text="修改")),
        ("delete_message", dict(message=original)),
        ("invite_group_members", dict(members=[3])),
        ("set_group_admin", dict(user=2, admin=True)),
        ("set_group_mute", dict(muted=False)),
        ("set_typing", dict(typing=True)),
    ):
        assert "error" in await reader.ask(method, conversation=room, **params), method
    await denied(reader, "delete_channel", -32009, conversation=room)


async def run():
    async with fixture() as (db, login, owner, reader, direct, _):
        other = await login("c", "c", True)
        second = await login("b", "d")
        await directory(owner)
        room = (await owner.ok("create_channel", title="项目公告"))["conversation"]
        scope = dict(conversation=room)
        original = (await owner.ok("send_message", **scope, client_id=1, text="历史通知"))["id"]
        await denied(owner, "unsubscribe_channel", -32009, **scope)
        await denied(reader, "subscribe_channel", -32006, conversation=direct)
        await denied(reader, "get_messages", -32006, **scope)
        page = await reader.ok("list_channels", query="项目")
        assert page == dict(next=0, channels=[dict(**scope, owner=1, owner_username="a", subscriber_count=0,
                                                    subscribed=False, title="项目公告")]), page
        duplicate = (await other.ok("create_channel", title="项目公告"))["conversation"]
        same_name = (await reader.ok("list_channels", query="项目公告"))["channels"]
        assert [(row["conversation"], row["owner_username"]) for row in same_name] == [(duplicate, "c"), (room, "a")]
        for query in (f"#{duplicate}", f"@channel_{duplicate}", f" @CHANNEL_{duplicate} "):
            found = await reader.ok("list_channels", query=query)
            assert found["channels"] == [same_name[0]] and found["next"] == 0
        assert not (await reader.ok("list_channels", query=f"#{direct}"))["channels"]
        await other.ok("delete_channel", conversation=duplicate)
        assert not (await reader.ok("list_channels", query=f"@channel_{duplicate}"))["channels"]
        responses = await asyncio.gather(*(device.ok("subscribe_channel", **scope) for device in (reader, second)))
        assert sorted(result["changed"] for result in responses) == [False, True]
        assert (await other.ok("subscribe_channel", **scope))["changed"]
        assert (await reader.ok("list_channels", query="项目"))["channels"][0]["subscriber_count"] == 2
        listed = await reader.conversations()
        channel, = [c for c in listed if c["id"] == room]
        assert channel["kind"] == "channel" and channel["speech_role"] == 0 and channel["unread"] == 0
        assert [m["id"] for m in (await reader.ok("get_members", **scope))["members"]] == [1]
        later = (await owner.ok("send_message", **scope, client_id=2, text="实时通知"))["id"]
        page = await reader.ok("get_messages", **scope)
        assert [m["id"] for m in page["messages"]] == [original, later]
        assert [r["user"] for r in page["read_positions"]] == [2]
        assert any(e.get("method") == "message" and e["params"]["id"] == later for e in reader.events)
        await reader.ok("mark_read", **scope, message=later)
        await owner.ok("get_messages", **scope)
        assert not any(e.get("method") == "read" and e["params"]["conversation"] == room for e in owner.events)
        await check_read_only(reader, room, original, later)
        vote = await owner.ok("send_message", **scope, client_id=3, text="下次发布时间", poll_options=["上午", "下午"])
        await reader.ok("vote_poll", **scope, message=vote["id"], choices=1)
        await reader.ok("mark_conversations_read", **scope)
        for user in (other, second, owner):
            await user.ok("sync", since=0)
            seen = [e["params"]["message"] for e in user.events
                    if e.get("method") == "read" and e["params"]["conversation"] == room]
            assert seen == ([later, vote["id"]] if user is second else []), seen
        assert (await reader.ok("unsubscribe_channel", **scope))["changed"]
        assert not (await second.ok("unsubscribe_channel", **scope))["changed"]
        await denied(second, "get_messages", -32006, **scope)
        assert any(e.get("method") == "conversation" and e["params"].get("removed")
                   and e["params"]["conversation"] == room for e in second.events)
        unseen = await owner.ok("send_message", **scope, client_id=4, text="退订之后")
        await reader.ok("sync", since=0)
        assert not any(e.get("method") == "message" and e["params"]["id"] == unseen["id"] for e in reader.events)
        await reader.ok("subscribe_channel", **scope)
        assert len((await reader.ok("get_messages", **scope))["messages"]) == 4
        with sqlite3.connect(db) as conn:
            assert conn.execute("SELECT DISTINCT sender_id FROM messages WHERE conversation_id=?", (room,)).fetchall() == [(1,)]
            assert not conn.execute("SELECT 1 FROM attachment_uploads WHERE conversation=?", (room,)).fetchone()
        assert (await owner.ok("delete_channel", **scope))["changed"]
        assert not (await owner.ok("delete_channel", **scope))["changed"]
        await denied(reader, "get_messages", -32006, **scope)
        orphan = await other.ok("create_channel", title="注销频道")
        await reader.ok("subscribe_channel", **orphan)
        await other.ok("delete_account", password="pass")
        await denied(reader, "get_messages", -32006, **orphan)
        assert (await reader.ok("list_channels", query="注销频道"))["channels"] == []
        assert any(e.get("method") == "conversation" and e["params"] == dict(**orphan, removed=True)
                   for e in reader.events)
        with sqlite3.connect(db) as conn:
            assert not conn.execute("PRAGMA foreign_key_check").fetchall()
        print("PASS channel directory, concurrent subscriptions, owner-only publishing, delivery, privacy and deletion")


if __name__ == "__main__":
    asyncio.run(run())
