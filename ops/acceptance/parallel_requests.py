import asyncio
import json

from fixture import Client, connect, database, fixture

ROWS = 4000
BODY = "Unrelated CONTENT 无关内容 " * 600


class Pipeline:
    def __init__(self, client):
        self.client = client
        self.names = {}

    async def send(self, name, method, **params):
        self.client.ident += 1
        self.names[self.client.ident] = name
        await self.client.ws.send(json.dumps(dict(jsonrpc="2.0", id=self.client.ident, method=method, params=params)))

    async def replies(self):
        received = []
        while len(received) < len(self.names):
            reply = json.loads(await asyncio.wait_for(self.client.ws.recv(), 60))
            if "id" in reply:
                assert "result" in reply, reply
                received.append((self.names[reply["id"]], reply["result"]))
        self.names.clear()
        return received


def seed(db, room):
    with database(db) as conn:
        conn.create_function("chat_search_tokens", 1, lambda text: text and "x")
        conn.executemany(
            "INSERT INTO messages(conversation_id,sender_id,body,created_at) VALUES(?,1,?,1)", [(room, BODY)] * ROWS
        )


async def main():
    async with fixture() as (db, login, a, b, direct, _):
        other = (await a.ok("create_group", title="大群", members=[2]))["conversation"]
        seed(db, other)
        lanes = Pipeline(a)

        async def slow(name="slow"):
            await lanes.send(name, "search_all_messages", query="ß")

        await slow()
        await lanes.send("fast", "get_messages", conversation=direct)
        assert [name for name, _ in await lanes.replies()] == ["fast", "slow"]
        print("PASS a fast read overtakes a slow one", flush=True)

        await slow()
        await lanes.send("write", "send_message", conversation=direct, text="写入", client_id=1)
        await lanes.send("read", "get_messages", conversation=direct)
        replies = await lanes.replies()
        assert [name for name, _ in replies] == ["write", "read", "slow"], [name for name, _ in replies]
        assert replies[1][1]["messages"][-1]["id"] == replies[0][1]["id"]
        print("PASS a write does not wait for an earlier read and a later read sees it", flush=True)

        for index in range(2, 42):
            await lanes.send(index, "send_message", conversation=direct, text=f"第 {index} 条", client_id=index)
            await lanes.send(-index, "get_messages", conversation=direct)
        replies = dict(await lanes.replies())
        ids = [replies[index]["id"] for index in range(2, 42)]
        assert ids == sorted(ids)
        for index in range(2, 42):
            assert replies[index]["id"] in [message["id"] for message in replies[-index]["messages"]]
        print("PASS writes keep their order and every read sees the writes before it", flush=True)

        for index in range(120):
            await lanes.send(index, "get_messages", conversation=direct)
        assert {name for name, _ in await lanes.replies()} == set(range(120))

        await slow()
        await lanes.send("password", "change_password", current_password="pass", new_password="next")
        await lanes.send("after", "get_messages", conversation=direct)
        assert [name for name, _ in await lanes.replies()] == ["slow", "password", "after"]
        async with connect(f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws") as ws:
            early = Pipeline(Client(ws))
            await early.send("login", "authenticate", username="a", password="next", device_secret="d" * 64)
            await early.send("read", "get_messages", conversation=direct)
            await early.send("write", "send_message", conversation=direct, text="登录之后", client_id=99)
            replies = await early.replies()
            assert replies[0][0] == "login" and replies[0][1]["authenticated"]
        await slow()
        await lanes.send("logout", "logout_session")
        assert [name for name, _ in await lanes.replies()] == ["slow", "logout"]
        await asyncio.wait_for(a.ws.wait_closed(), 10)
        print("PASS login, password and logout do not overlap other requests", flush=True)


if __name__ == "__main__":
    asyncio.run(main())
