import asyncio
import base64

from fixture import fixture
from group_profiles import png, prepare_avatar


async def run():
    async with fixture() as (_, _, owner, peer, direct, _):
        group = (await peer.ok("create_group", title="协作", members=[1]))["conversation"]
        channel = (await owner.ok("create_channel", title="公告"))["conversation"]
        created = await owner.ok("create_bot", name="助手")
        bot = created["bot"]["id"]
        room = created["bot"]["conversation"]
        target = dict(bot_id=bot)
        profile = dict(**target, name=" 助手二号 ", description="进度", can_receive=True, can_upload=False)
        grant = dict(**target, conversation=group, alias="Build_1", can_receive=True, can_send=True, can_upload=False)

        async def denied(client, method, **params):
            reply = await client.ask(method, **params)
            assert reply.get("error", {}).get("code") == -32009, (method, reply)

        async def bindings():
            return (await owner.ok("list_bot_bindings", **target))["bindings"]

        async def members():
            return [m["id"] for m in (await owner.ok("get_members", conversation=group))["members"]]

        await denied(peer, "update_bot", **profile)
        await denied(peer, "delete_bot", **target)
        await denied(peer, "list_bot_bindings", **target)
        await denied(peer, "set_bot_binding", **grant)
        await denied(peer, "begin_avatar_upload", size=10, **target)
        assert (await owner.ok("update_bot", **profile))["changed"]
        assert not (await owner.ok("update_bot", **profile))["changed"]
        info = (await owner.ok("list_bots"))["bots"][0]
        assert info["name"] == "助手二号" and info["description"] == "进度" and not info["can_upload"]
        image = png((123, 29, 188))
        upload = await prepare_avatar(owner, image, **target)
        revision = (await owner.ok("finish_avatar_upload", upload=upload))["avatar_revision"]
        avatar = dict(user=bot, revision=revision, offset=0)
        assert "error" in await peer.ask("get_avatar", **avatar)
        assert (await owner.ok("list_bot_bindings", **target))["targets"] == [
            dict(conversation=channel, title="公告", channel=True)
        ]
        await denied(owner, "set_bot_binding", **grant)
        await denied(owner, "set_bot_binding", **dict(grant, conversation=direct))
        await peer.ok("set_group_admin", conversation=group, user=1, admin=True)
        assert "error" in await owner.ask("invite_group_members", conversation=group, members=[bot])
        assert "error" in await owner.ask("set_bot_binding", **dict(grant, alias="错误"))
        await owner.ok("send_message", conversation=group, client_id=1, text="旧消息")
        await owner.ok("set_bot_binding", **grant)
        first, = await bindings()
        assert first["visible_after"] > 0 and first["alias"] == "Build_1"
        assert bot in await members()
        rows = (await peer.ok("get_members", conversation=group))["members"]
        assert next(m["username"] for m in rows if m["id"] == bot) == "bot@Build_1"
        assert base64.b64decode((await peer.ok("get_avatar", **avatar))["data"]) == image
        await denied(peer, "set_group_admin", conversation=group, user=bot, admin=True)
        await denied(peer, "transfer_group_owner", conversation=group, user=bot)
        second = (await owner.ok("create_bot", name="其他"))["bot"]["id"]
        await denied(owner, "set_bot_binding", **dict(grant, bot_id=second, alias="build_1"))
        await peer.ok("remove_group_member", conversation=group, user=bot)
        assert not await bindings() and bot not in await members()
        await owner.ok("send_message", conversation=group, client_id=2, text="间隔")
        await owner.ok("set_bot_binding", **grant)
        assert (await bindings())[0]["visible_after"] > first["visible_after"]
        await peer.ok("set_group_admin", conversation=group, user=1, admin=False)
        assert not await bindings() and bot not in await members()
        await owner.ok("set_bot_binding", **dict(grant, conversation=channel))
        assert not (await bindings())[0]["can_receive"]
        assert (await owner.ok("remove_bot_binding", **target, conversation=channel))["changed"]
        assert not await bindings()
        await owner.ok("send_message", conversation=room, client_id=3, text="归档")
        await peer.ok("set_group_admin", conversation=group, user=1, admin=True)
        await owner.ok("set_bot_binding", **grant)
        for index in range(30):
            await owner.ok("create_bot", name=f"配额{index}")
        await denied(owner, "create_bot", name="超额")
        pending = await prepare_avatar(owner, image, **target)
        assert (await owner.ok("delete_bot", **target))["changed"]
        await denied(owner, "finish_avatar_upload", upload=pending)
        await denied(owner, "rotate_bot_token", **target)
        await denied(owner, "set_bot_binding", **grant)
        assert bot not in await members()
        assert not any(b["id"] == bot for b in (await owner.ok("list_bots"))["bots"])
        assert (await owner.ok("get_messages", conversation=room))["messages"][-1]["text"] == "归档"
        assert (await owner.ok("create_bot", name="助手"))["bot"]["id"] != bot
        # The first remaining member by join time is a bot. Account retirement
        # must transfer the group to the remaining person instead.
        owned = (await owner.ok("create_group", title="交接", members=[2]))["conversation"]
        await owner.ok("set_bot_binding", **dict(grant, bot_id=second, conversation=owned))
        await peer.ok("leave_group", conversation=owned)
        await owner.ok("invite_group_members", conversation=owned, members=[2])
        await owner.ok("delete_account", password="pass")
        left = (await peer.ok("get_members", conversation=owned))["members"]
        assert [(m["id"], m["role"]) for m in left] == [(2, "owner")]
        print("PASS Bot profile, avatar, group and channel bindings, removal, history, quota and succession")


if __name__ == "__main__":
    asyncio.run(run())
