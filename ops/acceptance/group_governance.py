import asyncio

from fixture import fixture


async def error(client, method, expected, **params):
    response = await client.ask(method, **params)
    assert response.get("error", {}).get("code") == expected, response


async def run():
    async with fixture() as (_, login, owner, member, *_):
        c = await login("c", "c", True)
        d = await login("d", "d", True)
        group = (await owner.ok("create_group", title="治理", members=[2]))["conversation"]
        permanent = (await owner.ok("create_group_invite", conversation=group))["token"]

        async def manage(action, who=owner, **params):
            return await who.ok("group_governance", conversation=group, action=action, **params)

        async def issue(uses=1, seconds=300):
            return (await manage("issue", max_uses=uses, seconds=seconds))["issued"]

        async def respond(user, accept=True):
            return (await owner.ok("respond_group_join_request", conversation=group, user=user, accept=accept))["changed"]

        await error(member, "group_governance", -32009, conversation=group, action="inspect")
        await error(owner, "group_governance", -32602, conversation=group, action="issue", seconds=-1, max_uses=1)
        one = await issue()
        two = await issue(2)
        assert len({permanent, one, two}) == 3
        assert (await member.ok("join_group", token=one))["state"] == "member"
        assert (await c.ok("join_group", token=one))["state"] == "joined"
        await error(d, "join_group", -32014, token=one)
        await owner.ok("set_group_admin", conversation=group, user=3, admin=True)
        for target in (1, 3):
            await error(c, "group_governance", -32009, conversation=group, action="ban", user=target)
        state = await manage("ban", c, user=2)
        assert state["bans"] == [{"user": 2, "username": "b"}], state
        for token in (permanent, two):
            await error(member, "join_group", -32014, token=token)
        await error(owner, "invite_group_members", -32009, conversation=group, members=[2])
        assert (await manage("unban", user=2))["bans"] == []
        assert (await member.ok("join_group", token=two))["state"] == "joined"
        assert (await manage("inspect"))["invites"][0]["uses"] == 1
        await member.ok("leave_group", conversation=group)
        await owner.ok("set_group_join_approval", conversation=group, required=True)
        for applicant in (member, d):
            assert (await applicant.ok("join_group", token=two))["state"] == "pending"
        assert await respond(4, False)
        await d.ok("join_group", token=two)
        assert await respond(2)
        assert not await respond(4)
        revoked = await issue()
        await d.ok("join_group", token=revoked)
        assert (await manage("revoke", token=revoked))["changed"]
        assert not await respond(4)
        expiring = await issue(seconds=1)
        await d.ok("join_group", token=expiring)
        await asyncio.sleep(1.05)
        await error(d, "join_group", -32014, token=expiring)
        assert not await respond(4)
        assert not (await owner.ok("get_group_join_requests", conversation=group))["requests"]
        checkpoint = (await owner.ok("sync", since=0))["revision"]
        await d.ok("join_group", token=permanent)
        delta = await owner.ok("sync", since=checkpoint)
        assert any(room["id"] == group and room["join_requests"] == 1 for room in delta["conversations"]), delta
        assert await respond(4)
        await owner.ok("set_group_join_approval", conversation=group, required=False)
        for applicant in (member, d):
            await applicant.ok("leave_group", conversation=group)
        last = await issue()
        replies = await asyncio.gather(*(applicant.ask("join_group", token=last) for applicant in (member, d)))
        assert sum(r.get("result", {}).get("state") == "joined" for r in replies) == 1, replies
        assert sum(r.get("error", {}).get("code") == -32014 for r in replies) == 1, replies
        result = await manage("inspect")
        assert result["invites"] == []
        assert {e["action"] for e in result["events"]} >= {"ban", "unban", "issue", "accept", "reject", "revoke", "promote"}
        assert (await owner.ok("get_group_invite", conversation=group))["token"] == permanent


if __name__ == "__main__":
    asyncio.run(run())
