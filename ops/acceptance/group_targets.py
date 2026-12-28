import asyncio

from fixture import fixture


async def run():
    async with fixture() as (_, _, owner, member, *_):
        group = (await owner.ok("create_group", title="管理权限", members=[2]))["conversation"]

        async def rejected(actor, method, user, code, reason, **fields):
            result = await actor.ask(method, conversation=group, user=user, **fields)
            error = result["error"]
            assert (error["code"], error["message"]) == (code, reason), (method, error)

        owner_error = "The owner cannot be an administrator"
        target_error = "Use leave_group to leave; ownership must be transferred to another administrator"
        for enabled in (True, False):
            await rejected(owner, "set_group_admin", 1, -32602, owner_error, admin=enabled)
        for method in ("transfer_group_owner", "remove_group_member"):
            await rejected(owner, method, 1, -32602, target_error)
        for method in ("remove_group_member", "transfer_group_owner"):
            await rejected(member, method, 2, -32009, "Group permission denied")
        await owner.ok("set_group_admin", conversation=group, user=2, admin=True)
        await rejected(member, "remove_group_member", 2, -32602, target_error)
        await owner.ok("transfer_group_owner", conversation=group, user=2)
        print("PASS 群主、管理员和普通成员的操作目标校验、权限顺序及转让")


if __name__ == "__main__":
    asyncio.run(run())
