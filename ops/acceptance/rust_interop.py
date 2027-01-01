import argparse
import asyncio
import json
import os
from contextlib import AsyncExitStack, contextmanager
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.request

from bots import get
from channel_post import post
from isolated import Client, connect, login, port, process
from update_feed import check_feed


STORAGE = dict(
    CHAT_S3_ENDPOINT="127.0.0.1:1",
    CHAT_S3_BUCKET="isolated",
    CHAT_S3_ACCESS_KEY="local",
    CHAT_S3_SECRET_KEY="local",
    CHAT_S3_HTTPS="0",
    CHAT_S3_REGION="us-east-1",
)


async def check_routes(client):
    source = Path(__file__).resolve().parents[2] / "src/chat_session.cpp"
    routes = re.findall(r'\{"(\w+)", &chat_session::\w+(?:, request_access::k(\w+))?\}', source.read_text())
    assert routes
    for name, access in routes:
        response = await client.ask(name)
        code = response.get("error", {}).get("code")
        assert code == (-32602 if access == "SignIn" else -32001), (name, code)
    assert (await client.ask("unknown_method"))["error"]["code"] == -32601
    print(f"PASS {len(routes)} C++ routes and access checks")


def check_lock(db, other):
    try:
        result = subprocess.run(
            [other, str(port()), "8", db],
            env=dict(os.environ, **STORAGE),
            capture_output=True,
            timeout=5,
        )
    except subprocess.TimeoutExpired as err:
        raise AssertionError(f"{other} opened an active database") from err
    assert result.returncode > 0, result


async def check_missing_upload(client, query_error):
    for method, reason in (
        ("finish_attachment", "Attachment upload incomplete"),
        ("query_attachment", query_error),
    ):
        missing = await client.ask(method, upload=11)
        assert missing.get("error") == {"code": -32008, "message": reason}, missing


def bot_api(url):
    return url.replace("ws://", "http://").removesuffix("/ws") + "/api/v1/bot/"


async def switch(db, first, second):
    listen = port()
    origin = f"127.0.0.1:{listen}"
    url = f"ws://{origin}/ws"
    feed = db.with_suffix(".updates")
    feed.mkdir()
    manifest = feed / "iced-linux-x86_64.json"
    manifest.write_bytes(b'{"version":1}')
    env = dict(os.environ, **STORAGE, CHAT_UPDATE_DIR=str(feed))

    @contextmanager
    def backend(server):
        command = [server, str(listen), "8", db, "--bind", "127.0.0.1"]
        with process(command, env, f"http://{origin}/health"):
            with urllib.request.urlopen(f"http://{origin}/api/v1/updates/{manifest.name}", timeout=5) as response:
                assert response.read() == manifest.read_bytes()
            yield

    device = "a" * 64
    with backend(first):
        check_lock(db, second)
        async with AsyncExitStack() as stack:
            a = Client(await stack.enter_async_context(connect(url)))
            await check_routes(a)
            await a.ok("register", username="甲", password="old-pass")
            invalid = await a.ask("authenticate", username="甲", password="pass", device_secret="invalid")
            assert invalid.get("error", {}).get("code") == -32602, invalid
            auth = await a.ok("authenticate", username="甲", password="old-pass", device_secret=device)
            async with connect(url) as ws:
                mirror = Client(ws)
                shared = await mirror.ok("resume_session", token=auth["token"], device_secret=device)
                assert shared["session"] == auth["session"]
                await a.ok("change_password", current_password="old-pass", new_password="pass")
                event = json.loads(await asyncio.wait_for(ws.recv(), 5))
                assert event["method"] == "login_sessions_changed", event
                sessions = (await mirror.ok("list_login_sessions"))["sessions"]
                assert [s["id"] for s in sessions] == [auth["session"]]
            b = await login(stack, url, "乙", "b", True)
            await a.ok("send_friend_request", user=2)
            await b.ok("respond_friend_request", user=1, accept=True)
            room = (await a.ok("open_direct_conversation", user=2))["conversation"]
            params = dict(conversation=room, client_id=11, text="切换前")
            original = await a.ok("send_message", **params)
            await check_missing_upload(a, "Upload unavailable")
            channel = await a.ok("create_channel", title="双端互通")
            await b.ok("subscribe_channel", **channel)
            await a.ok("send_message", **channel, client_id=13, text="频道消息")
            group = (await a.ok("create_group", title="跨服务端话题", members=[2]))["conversation"]
            invite = await a.ok("group_governance", conversation=group, action="issue", seconds=600, max_uses=1)
            bot = await a.ok("create_bot", name="发布助手")
            target = dict(bot_id=bot["bot"]["id"], conversation=group)
            await a.ok("set_bot_binding", **target, alias="release", can_receive=True, can_send=True, can_upload=False)
            root = await b.ok("send_message", conversation=group, client_id=21, text="@release 进度")
            report = dict(text="已完成", reply_to=root["id"])
            api = bot_api(url)
            reply = post(api + "sendMessage", bot["token"], report, key="publish", conversation=group)
    with backend(second):
        check_lock(db, first)
        async with AsyncExitStack() as stack:
            a = Client(await stack.enter_async_context(connect(url)))
            restored = await a.ok("resume_session", token=auth["token"], device_secret=device)
            assert restored["user"] == auth["user"]
            assert (await a.ok("send_message", **params))["id"] == original["id"]
            b = await login(stack, url, "乙", "b")
            await b.ok("send_message", conversation=room, client_id=12, text="切换后")
            assert (await b.ok("get_messages", **channel))["messages"][0]["text"] == "频道消息"
            denied = await b.ask("send_message", **channel, client_id=14, text="订阅者")
            assert denied["error"]["code"] == -32006, denied
            await a.ok("send_message", **channel, client_id=15, text="继续发布")
            api = bot_api(url)
            updates = get(api + "getUpdates?scope=all", bot["token"])["updates"]
            assert [u["update_id"] for u in updates] == [root["id"]]
            assert post(api + "sendMessage", bot["token"], report, key="publish", conversation=group) == reply
            await a.ok("remove_bot_binding", **target)
            guest = await login(stack, url, "丙", "c", True)
            assert (await guest.ok("join_group", token=invite["issued"]))["state"] == "joined"
    with backend(first):
        async with AsyncExitStack() as stack:
            a = Client(await stack.enter_async_context(connect(url)))
            assert (await a.ok("authenticate", username="甲", password="pass"))["authenticated"]
            await check_missing_upload(a, "Device authentication required")
            rows = (await a.ok("get_messages", conversation=room))["messages"]
            assert [row["text"] for row in rows] == ["切换前", "切换后"], rows
            rows = (await a.ok("get_messages", **channel))["messages"]
            assert [row["text"] for row in rows] == ["频道消息", "继续发布"], rows
            rows = (await a.ok("get_messages", conversation=group, thread=reply))["messages"]
            assert [m["id"] for m in rows] == [root["id"], reply]
            assert not (await a.ok("group_governance", conversation=group, action="inspect"))["invites"]
            api = bot_api(url)
            post(api + "sendMessage", bot["token"], report, key="publish", conversation=group, status=403)
    print("PASS shared Bot bindings, reply threads, idempotency, unbinding and invite quotas")
    print(f"PASS {first} -> {second} -> {first} lock, login, password change, resume, history, retry, upload errors and channels")


async def run():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rust", type=Path, default=Path("target/debug/chat-server"))
    parser.add_argument("--cpp", type=Path)
    args = parser.parse_args()
    for server in (args.rust, args.cpp):
        if server:
            check_feed(server, STORAGE)
    with tempfile.TemporaryDirectory(prefix="chat-interop-") as tmp:
        await switch(Path(tmp) / "rust.db", args.rust, args.cpp or args.rust)
        if args.cpp:
            await switch(Path(tmp) / "cpp.db", args.cpp, args.rust)


if __name__ == "__main__":
    asyncio.run(run())
