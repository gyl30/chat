import asyncio

from fixture import fixture


async def run():
    async with fixture() as (_, _, sender, reader, *_):
        room = (await sender.ok("create_group", title="提及边界", members=[2]))["conversation"]
        examples = [
            ("@bⓐ", True), ("का@b", True), ("@b\u0301", True), ("@b。", True),
            ("猫@b", False), ("@bⅣ", False), ("@b₂", False), ("@@b", False), ("@b_", False),
        ]
        hits = []
        for cid, (text, expected) in enumerate(examples, 1):
            msg = await sender.ok(
                "send_message", conversation=room, client_id=cid, text=text
            )
            assert [m["user"] for m in msg["mentions"]] == ([2] if expected else []), text
            if expected:
                hits.append(msg["id"])

        async def check_hits():
            page = await reader.ok("search_all_messages", conversation=room, mentions_me=True)
            assert [m["id"] for m in page["messages"]] == hits[::-1], page

        await check_hits()
        await sender.ok("edit_message", conversation=room, message=hits.pop(), text="不再提及")
        await check_hits()
        print("PASS 群聊提及的 Unicode 边界、搜索和编辑同步")


if __name__ == "__main__":
    asyncio.run(run())
