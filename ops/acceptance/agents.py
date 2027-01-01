import argparse
import asyncio
import json
import os
from pathlib import Path
import sys

from bots import get
from channel_post import post
from fixture import database, restartable_fixture


async def exercise(first, second, binary):
    async with restartable_fixture(first) as ((db, login, owner, peer, _, _), restart):
        api = f"http://127.0.0.1:{owner.ws.remote_address[1]}/api/v1/bot/"
        group = (await owner.ok("create_group", title="开发", members=[2]))["conversation"]
        await owner.ok("create_channel", title="未授权")
        issued = await owner.ok("create_bot", name="任务助手")
        token, bot = issued["token"], issued["bot"]
        private = bot["conversation"]
        env = dict(os.environ, CHAT_BOT_URL=api.removesuffix("/api/v1/bot/"), CHAT_BOT_TOKEN=token)
        config = db.parent / "bridge.json"
        state = db.parent / "state.json"
        config.write_text(json.dumps({
            "state": str(state), "offset": 0, "default": "dev", "report_state": True,
            "sessions": {
                "dev": {"adapter": "json", "program": sys.executable,
                        "args": ["-c", "import json; print(json.dumps(dict(text='question',waiting=True)))"]},
                "qa": {"program": "/bin/cat", "require_approval": True},
            },
            "roles": {"review": "qa"},
            "groups": {str(group): {"users": [1, 2], "sessions": ["dev"]}},
        }))

        async def invoke(*args, data=b""):
            proc = await asyncio.create_subprocess_exec(binary, *args, env=env, stdin=-1, stdout=-1)
            try:
                output, _ = await asyncio.wait_for(proc.communicate(data), 15)
                assert proc.returncode == 0
                return output
            finally:
                if proc.returncode is None:
                    proc.kill()
                    await proc.wait()

        async def entries():
            return (await owner.ok("agent_inbox"))["entries"]

        async def send(text, room=private, author=None):
            nonlocal client_id
            client_id += 1
            sent = await (author or owner).ok("send_message", conversation=room, text=text, client_id=client_id)
            await invoke("bridge", config, "--once")
            return sent["id"]

        client_id = 100
        assert not get(api + "getMe", token)["targets"]
        await owner.ok("set_bot_binding", conversation=group, bot_id=bot["id"], alias="helper",
                       can_send=True, can_receive=True, can_upload=False)
        request = dict(jsonrpc="2.0", id=1, method="tools/call", params=dict(name="chat_get_me"))
        mcp = json.loads(await invoke("mcp", data=json.dumps(request).encode() + b"\n"))
        me = json.loads(mcp["result"]["content"][0]["text"])
        assert me.pop("local_uploads") is False
        assert me == json.loads(await invoke("me"))
        assert me["targets"] == [dict(conversation=group, title="开发", channel=False, alias="helper",
                                      can_receive=True, can_send=True, can_upload=False)]
        endpoint = api + "setAgentState"
        for changes in (dict(phase="other"), dict(id=-1), dict(session="unsafe *"), dict(prompt="text")):
            entry = dict(id=1, session="dev", phase="Running")
            post(endpoint, token, dict(tasks=[entry | changes]), status=400)
        post(endpoint, token, dict(tasks=[entry, entry]), status=400)
        post(endpoint, token, dict(tasks=[]), conversation=private, status=400)
        assert await entries() == []
        assert "message_id" not in json.loads(await invoke("watch","--notify"))
        start = await send("开始")
        row, = await entries()
        assert row["phase"] == "WaitingReply" and row["online"] and row["task"] == start, row
        assert not (await peer.ok("agent_inbox"))["entries"]
        assert "error" in await peer.ask("agent_inbox", owner_id=1)
        with database(db) as connection:
            connection.execute("UPDATE agent_snapshots SET seen=unixepoch()-120")
        connection.close()
        assert not (await entries())[0]["online"]
        notice = json.loads(await invoke("watch", "--notify"))
        assert notice["message_id"] > 0
        await restart(second)
        owner, peer = await login("a", "a"), await login("b", "b")
        assert not (await entries())[0]["online"]
        assert notice == json.loads(await invoke("watch", "--notify"))
        more = await send(f"/continue {start} 确认")
        hand = await send(f"/handoff {more} @review 请复核")
        assert (await entries())[0]["phase"] == "PendingApproval"
        await send("/inbox")
        await send(f"/close {start}")
        assert (await entries())[0]["phase"] == "PendingApproval"
        await send(f"/approve {hand}")
        assert (await entries())[0]["phase"] == "Completed"
        await send(f"/close {hand}")
        assert [r["task"] for r in await entries()] == [0]
        await send(f"/reopen {hand}")
        assert [r["task"] for r in await entries()] == [hand, more, start]
        task = await send("@helper 群任务", group, peer)
        assert (await entries())[0]["conversation"] == group
        await send(f"@helper /handoff {task} @review 禁止跨权限", group, peer)
        await send(f"@helper /cancel {task}", group)
        assert (await entries())[0]["phase"] == "WaitingReply"
        await send(f"@helper /cancel {task}", group, peer)
        assert (await entries())[0]["phase"] == "Cancelled"
        retry = await send(f"@helper /retry {task}", group, peer)
        assert (await entries())[0]["task"] == retry
        assert json.loads(state.read_text())["queue"]["tasks"][-1]["prompt"] == "群任务"
        await owner.ok("remove_bot_binding", bot_id=bot["id"], conversation=group)
        assert all(r["conversation"] != group for r in await entries())
        assert all("prompt" not in record for record in await entries())
        await owner.ok("revoke_bot_token", bot_id=bot["id"])
        assert await entries() == []
        post(endpoint, token, dict(tasks=[]), status=401)
        print(f"Agent {first.name} → {second.name} OK")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for name in ("cpp", "rust", "bot"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    asyncio.run(exercise(args.cpp, args.rust, args.bot))
    asyncio.run(exercise(args.rust, args.cpp, args.bot))
