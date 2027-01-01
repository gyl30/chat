import asyncio
import json
import os
from pathlib import Path
import tempfile
import urllib.request

from bots import get
from channel_post import post
from fixture import fixture
from isolated import Store, begin, put


async def bridge(bot_bin, api, token, owner, peer, group):
    ignored = await owner.ok("send_message", conversation=group, client_id=60, text="@build_bot 忽略")
    wanted = await peer.ok("send_message", conversation=group, client_id=61, text="@BUILD_bot 流式回显")
    with tempfile.TemporaryDirectory() as root:
        config = Path(root) / "config.json"
        config.write_text(json.dumps({
            "state": str(Path(root) / "state.json"), "default": "echo", "offset": ignored["id"],
            "groups": {str(group): {"users": [2], "sessions": ["echo"]}},
            "sessions": {"echo": {"program": "/bin/cat", "args": [], "stream": True}},
        }))
        for _ in range(2):
            proc = await asyncio.create_subprocess_exec(
                bot_bin, "bridge", str(config), "--once",
                env=dict(os.environ, CHAT_BOT_URL=api.removesuffix("/api/v1/bot/"), CHAT_BOT_TOKEN=token),
            )
            try:
                assert await asyncio.wait_for(proc.wait(), 25) == 0
            finally:
                if proc.returncode is None:
                    proc.kill()
                    await proc.wait()
    rows = (await owner.ok("get_messages", conversation=group))["messages"]
    answers = [m for m in rows if (m.get("reply") or {}).get("id") in {ignored["id"], wanted["id"]}]
    assert len(answers) == 1 and answers[0]["reply"]["id"] == wanted["id"], answers
    assert answers[0]["text"] == "流式回显", answers


async def run(storage=None):
    async with fixture(storage=storage) as (_, _, owner, peer, direct, _):
        api = f"http://127.0.0.1:{owner.ws.remote_address[1]}/api/v1/bot/"
        group = (await owner.ok("create_group", title="项目", members=[2]))["conversation"]
        channel = (await owner.ok("create_channel", title="发布"))["conversation"]
        issued = await owner.ok("create_bot", name="助手")
        token, bot = issued["token"], issued["bot"]
        private = bot["conversation"]
        send = api + "sendMessage"
        report = dict(text="任务进度")

        async def bind(room, receive=True, send=True):
            await owner.ok("set_bot_binding", conversation=room, alias="build_bot", bot_id=bot["id"],
                           can_send=send, can_upload=False, can_receive=receive)

        def inbox():
            return [row["message"] for row in get(api + "getUpdates?scope=all", token)["updates"]]

        post(send, token, report, conversation=group, status=403)
        post(send, token, report, conversation=direct, status=403)
        for bad in ("0", "-1", "1x", "+1"):
            post(send, token, report, conversation=bad, status=400)
        for bad in ("scope=group", "scope=all&scope=all"):
            get(api + "getUpdates?" + bad, token, 400)
        await peer.ok("send_message", conversation=group, client_id=1, text="@build_bot 旧消息")
        await bind(group, send=False)
        post(send, token, report, conversation=group, status=403)
        await bind(group)
        mid = post(send, token, report, conversation=group, key="task")
        assert post(send, token, report, conversation=group, key="task") == mid
        post(send, token, report, conversation=private, key="task", status=409)
        post(api + "sendChatAction", token, dict(typing=True), conversation=group)
        post(api + "sendDocument", token, {}, conversation=group, status=403)
        post(api + "editMessage", token, dict(text="完成", message_id=mid), conversation=group)
        for i, text in enumerate(("普通消息", "@buildXbot", "@build_bot2", "转发 @build_bot"), 2):
            await peer.ok("send_message", conversation=group, client_id=i, text=text)
        other = await owner.ok("create_bot", name="助手二")
        await owner.ok("set_bot_binding", conversation=group, alias="other", bot_id=other["bot"]["id"],
                       can_send=True, can_upload=False, can_receive=True)
        post(send, other["token"], dict(text="@build_bot 不应触发"), conversation=group)
        assert inbox() == []
        mention = await peer.ok("send_message", conversation=group, client_id=10, text="@BUILD_bot 开始")
        reply = await peer.ok("send_message", conversation=group, client_id=11, text="继续", reply_to=mid)
        command = await owner.ok("send_message", conversation=private, client_id=50, text="状态")
        legacy = get(api + "getUpdates", token)["updates"]
        assert len(legacy) == 1 and set(legacy[0]["message"]) == {"id", "text", "timestamp", "reply_to"}
        messages = inbox()
        assert [m["id"] for m in messages] == [mention["id"], reply["id"], command["id"]], messages
        assert messages[0]["alias"] == "build_bot" and messages[0]["sender"] == 2
        assert messages[1]["reply_to"] == mid and messages[1]["conversation"] == group
        assert messages[2]["alias"] is None and messages[2]["conversation"] == private
        get(api + f"getFile?message_id={mid}", token, 403)
        if storage:
            data = b"job report"
            grant = await begin(peer, group, 80, data)
            await peer.ok("confirm_attachment", upload=80, number=1, etag=put(grant["url"], data))
            file = await peer.ok("finish_attachment", upload=80, caption="@build_bot 文件")
            item = inbox()[-1]
            assert item["id"] == file["id"] and item["attachment"]["size"] == len(data), item
            url = api + f"getFile?message_id={file['id']}"
            get(url, other["token"], 403)
            downloaded = get(url, token)
            assert downloaded["checksum"] == item["attachment"]["checksum"]
            with urllib.request.urlopen(downloaded["url"], timeout=10) as response:
                assert response.read() == data
        if bot_bin := os.getenv("CHAT_BOT_BIN"):
            await bridge(bot_bin, api, token, owner, peer, group)
        await bind(channel, receive=False)
        cid = post(send, token, report, conversation=channel)
        post(api + "editMessage", token, dict(text="已发布", message_id=cid), conversation=channel)
        post(api + "sendChatAction", token, dict(typing=True), conversation=channel, status=403)
        own = await owner.ok("send_message", conversation=channel, client_id=12, text="仅本人")
        post(api + "editMessage", token, dict(text="修改", message_id=own["id"]), conversation=channel, status=403)
        await owner.ok("remove_bot_binding", bot_id=bot["id"], conversation=group)
        assert inbox() == [messages[-1]]
        post(send, token, report, conversation=group, status=403)
        if storage:
            get(url, token, 403)
        await bind(group)
        assert inbox() == [messages[-1]]


if __name__ == "__main__":
    if os.getenv("SILO_BIN"):
        with tempfile.TemporaryDirectory() as root, Store().node(Path(root) / "objects") as (_, settings):
            asyncio.run(run(settings))
    else:
        asyncio.run(run())
