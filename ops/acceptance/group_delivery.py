import asyncio
from contextlib import closing

from fixture import database, fixture


async def main():
    async with fixture() as (db, login, owner, peer, *_):
        room = (await owner.ok("create_group", title="多人协作", members=[2]))["conversation"]
        users = range(3, 513)
        with closing(database(db)) as conn, conn:
            conn.executemany(
                "INSERT INTO users(id,username,password_hash) SELECT ?,?,password_hash FROM users WHERE id=1",
                ((user, f"member{user}") for user in users),
            )
            conn.executemany(
                "INSERT INTO conversation_members(conversation_id,user_id) VALUES(?,?)",
                ((room, user) for user in users),
            )
        members = (await peer.ok("get_members", conversation=room))["members"]
        assert sorted(m["id"] for m in members) == list(range(1, 513))
        companion = await login("b", "c")
        long_text = "## 构建记录\n\n" + "阶段完成，检查通过。📦\n" * 768
        params = dict(conversation=room, client_id=501, text=long_text, markdown=True)
        first = await owner.ok("send_message", **params)
        assert (await owner.ok("send_message", **params))["id"] == first["id"]
        reply = await peer.ok("send_message", conversation=room, reply_to=first["id"], client_id=601, text="收到")
        await companion.ws.close()
        reconnected = await login("b", "c")
        for client in (owner, peer, reconnected):
            rows = (await client.ok("get_messages", conversation=room))["messages"]
            assert [m["id"] for m in rows] == [first["id"], reply["id"]]
            assert rows[0]["text"] == long_text and rows[0]["markdown"]
            assert rows[1]["reply"]["id"] == first["id"]
        print("PASS 512-member group, long Markdown, idempotent retry, reply and multi-device reconnect")


if __name__ == "__main__":
    asyncio.run(main())
