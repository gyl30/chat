import asyncio
import itertools

from fixture import fixture


async def run():
    async with fixture() as (_, login, owner, peer, direct, _):
        group = (await owner.ok("create_group", title="话题", members=[2]))["conversation"]
        ids = itertools.count(1)

        async def send(text, parent=None):
            reply = dict(reply_to=parent) if parent else {}
            message = await owner.ok("send_message", conversation=group, client_id=next(ids), text=text, **reply)
            return message["id"]

        async def thread(client, anchor, expected, more=False, **params):
            result = await client.ok("get_messages", conversation=group, thread=anchor, **params)
            assert [m["id"] for m in result["messages"]] == expected, result
            assert result["has_more"] is more and not result["has_newer"]

        root = await send("# 联调")
        first = await send("进展", root)
        other = await send("# 另一个话题")
        nested = await send("跟进", first)
        sibling = await send("另一个分支", root)
        chain = [root, first, nested, sibling]
        await thread(peer, nested, chain)
        await thread(peer, other, [other])
        outsider = await login("c", "c", True)
        assert "error" in await outsider.ask("get_messages", conversation=group, thread=root)
        assert not (await peer.ok("get_messages", conversation=direct, thread=root))["messages"]
        for invalid in (dict(thread=0), dict(thread=root, after=0), dict(thread=root, category="files")):
            assert (await owner.ask("get_messages", conversation=group, **invalid))["error"]["code"] == -32602
        for i in range(50):
            chain.append(await send(str(i), chain[-1]))
        await thread(peer, first, chain[-50:], True)
        await thread(peer, chain[-1], chain[:4], before=chain[-50])
        await peer.ok("clear_history", conversation=group, through=first)
        await thread(peer, first, [])
        await thread(peer, nested, [nested])
        await owner.ok("delete_message", conversation=group, message=first)
        await thread(owner, nested, [nested])
        await thread(owner, root, [root, sibling], before=chain[4])


if __name__ == "__main__":
    asyncio.run(run())
