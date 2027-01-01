import asyncio
from contextlib import AsyncExitStack
import json
import os
from pathlib import Path
import secrets
import tempfile
import urllib.error
import urllib.request

from isolated import Store, chat, login


def post(url, token, body, mime="application/json", key=None, status=200, conversation=None):
    headers = {"Content-Type": mime}
    if conversation is not None:
        headers["X-Chat-Conversation"] = str(conversation)
    if token:
        headers["Authorization"] = "Bearer " + token
    if key:
        headers["Idempotency-Key"] = key
    if isinstance(body, dict):
        body = json.dumps(body).encode()
    req = urllib.request.Request(url, data=body, headers=headers)
    try:
        result = urllib.request.urlopen(req, timeout=30)
    except urllib.error.HTTPError as error:
        result = error
    with result:
        payload = result.read()
        assert result.status == status, (result.status, payload[:140])
        reply = json.loads(payload)
        assert reply["ok"] == (status == 200)
        return reply.get("message_id")


def file_form(kind, data):
    boundary = secrets.token_hex(14)
    head = (f'--{boundary}\r\nContent-Disposition: form-data; name="caption"\r\n\r\n附件说明\r\n'
            f'--{boundary}\r\nContent-Disposition: form-data; name="{kind}"; filename="通知.bin"\r\n'
            'Content-Type: application/octet-stream\r\n\r\n').encode()
    return head + data + f"\r\n--{boundary}--\r\n".encode(), "multipart/form-data; boundary=" + boundary


async def test(db, storage):
    with chat(db, storage, connection_slots=20) as ws:
        async with AsyncExitStack() as clients:
            owner = await login(clients, ws, "owner", "a", True)
            reader = await login(clients, ws, "reader", "b", True)
            room = (await owner.ok("create_channel", title="构建"))["conversation"]
            scope = {"conversation": room}
            await reader.ok("subscribe_channel", **scope)
            for method, args in [("create_publish_key", {"name": "test"}), ("list_publish_keys", {}),
                                 ("revoke_publish_key", {"key_id": 1})]:
                assert "error" in await reader.ask(method, **scope, **args)
            url = ws.replace("ws://", "http://").removesuffix("/ws") + f"/api/v1/channels/{room}/messages"
            created = await owner.ok("create_publish_key", name="build", **scope)
            token = created["token"]
            listed = await owner.ok("list_publish_keys", **scope)
            assert token not in str(listed) and listed["keys"][0]["last_used_at"] == 0
            msg = dict(text="**done**", markdown=True)
            post(url, None, msg, status=401)
            post(url.replace(f"/{room}/", f"/{room + 1}/"), token, msg, status=401)
            post(url, token, dict(text="x", conversation=2), status=400)
            post(url, token, dict(text="\n　"), status=400)
            post(url, token, dict(text="test", reply_to=1), status=400)
            post(url, token, b"x" * 65537, "text/plain", status=413)
            post(url, token, msg, key="invalid key", status=400)
            duplicate = await asyncio.gather(*(asyncio.to_thread(post, url, token, msg, key="job") for _ in range(4)))
            assert len(set(duplicate)) == 1
            post(url, token, dict(text="changed"), key="job", status=409)
            plain = post(url, token, "完成".encode(), "text/plain")
            reply = post(url, token, dict(text="收到", reply_to=plain))
            post(url, token, *file_form("image", b"bad"), status=415)
            for kind, data in [("image", b"\x89PNG\r\n\x1a\nimage"), ("file", b"x" * (16 * 1024 ** 2 + 11))]:
                args = file_form(kind, data)
                mid = await asyncio.to_thread(post, url, token, *args, key=kind)
                assert post(url, token, *args, key=kind) == mid
                resource = await reader.ok("get_attachment", **scope, message=mid)
                with urllib.request.urlopen(resource["url"]) as r:
                    assert r.read() == data
            messages = (await reader.ok("get_messages", **scope))["messages"]
            assert len(messages) == 5 and {plain, reply, duplicate[0]} <= {m["id"] for m in messages}
            assert sum(m.get("caption") == "附件说明" for m in messages) == 2
            assert any(e.get("method") == "message" for e in reader.events)
            assert (await owner.ok("list_publish_keys", **scope))["keys"][0]["last_used_at"] > 0
    with chat(db, storage, server=os.getenv("CHAT_RESTART_SERVER")) as ws:
        async with AsyncExitStack() as clients:
            owner = await login(clients, ws, "owner", "a")
            url = ws.replace("ws://", "http://").removesuffix("/ws") + f"/api/v1/channels/{room}/messages"
            assert post(url, token, msg, key="job") == duplicate[0]
            assert post(url, token, *file_form(kind, data), key=kind) == mid
            other = (await owner.ok("create_publish_key", name="backup", **scope))["token"]
            await owner.ok("revoke_publish_key", key_id=created["key_id"], **scope)
            post(url, token, msg, status=401)
            for i in range(60):
                last = post(url, other, msg, key=str(i))
            assert post(url, other, msg, key="59") == last
            post(url, other, msg, status=429)
            await owner.ok("delete_channel", **scope)
            post(url, other, msg, status=401)
    print("PASS channel publish, owner keys, replay, multipart, delivery and revocation")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        with Store().node(root / "objects") as (_, settings):
            asyncio.run(test(root / "chat.sqlite", settings))
