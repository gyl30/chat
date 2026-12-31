import asyncio
from contextlib import AsyncExitStack
import json
import os
from pathlib import Path
import sys
import tempfile
import urllib.error
import urllib.request

from channel_post import file_form, post
from isolated import Store, chat, login


def get(url, token, status=200):
    request = urllib.request.Request(url, headers={"Authorization": "Bearer " + token})
    try:
        result = urllib.request.urlopen(request, timeout=12)
    except urllib.error.HTTPError as error:
        result = error
    with result:
        reply = json.load(result)
        assert result.status == status and reply["ok"] == (status == 200), (result.status, reply)
        return reply


async def tools(binary, root, url, token, owner, room, command):
    async def run(*args, data=""):
        proc = await asyncio.create_subprocess_exec(
            binary, *args, env=dict(os.environ, CHAT_BOT_URL=url, CHAT_BOT_TOKEN=token),
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE,
        )
        try:
            output, error = await asyncio.wait_for(proc.communicate(data.encode()), 20)
        finally:
            if proc.returncode is None:
                proc.kill()
                await proc.wait()
        assert proc.returncode == 0, (args[0], error[:150])
        return output

    assert json.loads(await run("me"))["bot"]["conversation"] == room
    report = json.dumps({"stage": "构建", "summary": "测试通过", "event_id": "job-12"})
    first = json.loads(await run("hook", data=report))
    assert first["message_id"] == json.loads(await run("hook", data=report))["message_id"]
    requests = [
        {"method": "initialize", "id": 1, "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                                                    "clientInfo": {"name": "chat-test", "version": "1"}}},
        {"method": "notifications/initialized"},
        {"method": "tools/list", "id": 2},
        {"method": "tools/call", "id": 3, "params": {"name": "chat_send_message", "arguments": {"text": "来自 MCP"}}},
    ]
    lines = "".join(json.dumps(dict(item, jsonrpc="2.0")) + "\n" for item in requests)
    init, listing, response = [json.loads(line)["result"] for line in (await run("mcp", data=lines)).splitlines()]
    assert init["capabilities"]["tools"] is not None
    assert "chat_send_message" in {tool["name"] for tool in listing["tools"]}
    assert not response.get("isError") and json.loads(response["content"][0]["text"])["ok"]

    config = root / "bridge.json"
    config.write_text(json.dumps({
        "state": str(root / "offset.json"), "default": "echo", "offset": command["id"],
        "sessions": {"echo": {"program": "/bin/cat", "args": []}},
    }))
    for _ in range(2):
        await run("bridge", str(config), "--once")
    history = (await owner.ok("get_messages", conversation=room))["messages"]
    answers = [m for m in history if (m.get("reply") or {}).get("id") == command["id"]]
    assert len(answers) == 1 and answers[0]["text"] == command["text"]
    assert any(m["text"] == "来自 MCP" for m in history)
    agent = root / "delayed.py"
    agent.write_text("""import time, pathlib, sys
prompt = sys.stdin.read()
pathlib.Path("ready").touch()
for _ in range(100):
    if pathlib.Path("done").exists():
        sys.stdout.write("answer " + prompt)
        break
    time.sleep(0.05)
""")
    setup = json.loads(config.read_text())
    setup["sessions"]["echo"] = {"program": sys.executable, "args": [str(agent)], "cwd": str(root)}
    config.write_text(json.dumps(setup))
    old = await owner.ok("send_message", conversation=room, text="withdrawn", client_id=2)
    running = asyncio.create_task(run("bridge", str(config), "--once"))
    for _ in range(100):
        if (root / "ready").exists():
            break
        await asyncio.sleep(0.05)
    assert (root / "ready").exists()
    await owner.ok("delete_message", conversation=room, message=old["id"])
    (root / "done").touch()
    await running
    await owner.ok("send_message", conversation=room, text="next", client_id=3)
    await run("bridge", str(config), "--once")
    history = (await owner.ok("get_messages", conversation=room))["messages"]
    assert not any(m["text"] == "answer withdrawn" for m in history)
    assert sum(m["text"] == "answer next" for m in history) == 1
    print("PASS Bot CLI, Hook, MCP, bridge restart and withdrawn commands")


async def test(root, storage):
    db = root / "chat.sqlite"
    have_objects = bool(storage)
    storage = storage or dict(CHAT_S3_ENDPOINT="127.0.0.1:1", CHAT_S3_BUCKET="isolated",
                              CHAT_S3_ACCESS_KEY="local", CHAT_S3_SECRET_KEY="local", CHAT_S3_HTTPS="0")
    with chat(db, storage, connection_slots=20) as ws:
        async with AsyncExitStack() as clients:
            owner = await login(clients, ws, "owner", "a", True)
            other = await login(clients, ws, "other", "b", True)
            created = await owner.ok("create_bot", name="助手", description="项目总结")
            bot, token = created["bot"], created["token"]
            room = bot["conversation"]
            scope = {"conversation": room}
            assert bot["active"] and bot["can_receive"] and bot["can_upload"]
            assert bot in (await owner.ok("list_bots"))["bots"]
            assert room in [item["id"] for item in await owner.conversations()]
            assert not (await other.ok("list_bots"))["bots"]
            assert not (await other.ok("search_users", query="助手"))["users"]
            for method, params in [
                ("rotate_bot_token", {"bot_id": bot["id"]}), ("revoke_bot_token", {"bot_id": bot["id"]}),
                ("get_messages", scope), ("open_direct_conversation", {"user": bot["id"]}),
                ("send_friend_request", {"user": bot["id"]}),
            ]:
                assert "error" in await other.ask(method, **params), method

            url = ws.replace("ws://", "http://").removesuffix("/ws")
            api = url + "/api/v1/bot/"
            assert get(api + "getMe", token)["bot"] == bot
            get(api + "getMe", "invalid", 401)
            report = {"text": "**阶段汇报**", "markdown": True}
            send = api + "sendMessage"
            mid = post(send, token, report, key="build-1")
            assert mid and post(send, token, report, key="build-1") == mid
            post(send, token, {"text": "不同内容"}, key="build-1", status=409)
            post(api + "sendChatAction", token, {"typing": True})
            post(api + "sendChatAction", token, {"typing": False})
            assert post(api + "editMessage", token, {"message_id": mid, "text": "**已完成**"}) == mid
            message = (await owner.ok("get_messages", **scope))["messages"][0]
            assert message["from"] == bot["id"] and message["markdown"] and message["text"] == "**已完成**"
            assert [e["params"]["typing"] for e in owner.events if e.get("method") == "typing"] == [True, False]
            assert not get(api + "getUpdates", token)["updates"]
            post(api + "sendPhoto", token, *file_form("file", b"test"), status=415)
            await owner.ok("block_user", user=bot["id"])
            post(send, token, {"text": "blocked"}, status=403)
            await owner.ok("unblock_user", user=bot["id"])
            waiting = asyncio.create_task(asyncio.to_thread(get, api + "getUpdates?timeout=6", token))
            await asyncio.sleep(0.15)
            command = await owner.ok("send_message", **scope, text="继续测试", client_id=1)
            updates = (await waiting)["updates"]
            assert len(updates) == 1 and updates[0]["update_id"] == command["id"]
            assert updates[0]["message"]["text"] == command["text"]
            post(api + "editMessage", token, {"message_id": command["id"], "text": "changed"}, status=400)
            assert not get(api + f"getUpdates?offset={command['id'] + 1}", token)["updates"]
            if binary := os.getenv("CHAT_BOT_BIN"):
                await tools(binary, root, url, token, owner, room, command)

            restricted = await owner.ok("create_bot", name="助手", can_receive=False, can_upload=False)
            assert restricted["bot"]["id"] != bot["id"]
            get(api + "getUpdates", restricted["token"], 403)
            post(api + "sendDocument", restricted["token"], *file_form("file", b"test"), status=403)
            if have_objects:
                for method, field, data in [("sendPhoto", "image", b"\x89PNG\r\n\x1a\nimage"), ("sendDocument", "file", b"report")]:
                    args = file_form(field, data)
                    uploaded = post(api + method, token, *args, key=field)
                    assert uploaded == post(api + method, token, *args, key=field)
                    resource = await owner.ok("get_attachment", **scope, message=uploaded)
                    with urllib.request.urlopen(resource["url"]) as result:
                        assert result.read() == data
                print("PASS Bot photo and document upload, download and replay")

    with chat(db, storage, server=os.getenv("CHAT_RESTART_SERVER")) as ws:
        async with AsyncExitStack() as clients:
            owner = await login(clients, ws, "owner", "a")
            api = ws.replace("ws://", "http://").removesuffix("/ws") + "/api/v1/bot/"
            assert post(api + "sendMessage", token, report, key="build-1") == mid
            page = get(api + "getUpdates", token)["updates"]
            assert page[:1] == updates
            last = page[-1]["update_id"]
            waiting = asyncio.create_task(asyncio.to_thread(
                get, api + f"getUpdates?offset={last + 1}&timeout=5", token, 401
            ))
            await asyncio.sleep(0.15)
            new = (await owner.ok("rotate_bot_token", bot_id=bot["id"]))["token"]
            assert (await waiting)["error"] == "invalid_bot_token"
            get(api + "getMe", token, 401)
            assert get(api + "getMe", new)["bot"] == bot
            assert (await owner.ok("revoke_bot_token", bot_id=bot["id"]))["changed"]
            get(api + "getMe", new, 401)
            assert not next(b for b in (await owner.ok("list_bots"))["bots"] if b["id"] == bot["id"])["active"]
    print("PASS private Bot lifecycle, delivery, long polling, replay across restart and token rotation")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        if os.getenv("SILO_BIN"):
            with Store().node(root / "objects") as (_, settings):
                asyncio.run(test(root, settings))
        else:
            asyncio.run(test(root, {}))
