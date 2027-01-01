import asyncio
import hashlib
import os
from pathlib import Path
import sys
import tempfile
import urllib.request

from fixture import fixture

ROOT = Path(__file__).resolve().parents[2]
PYTHON = ROOT / "python"
sys.path.insert(0, str(PYTHON))
from chat_bot import Bot, BotError


async def examples(url, token, owner, room, message_id, group):
    target = Path(os.getenv("CARGO_TARGET_DIR", ROOT / "target"))
    rust = os.getenv("CHAT_BOT_EXAMPLE", target / "debug/examples/reply")
    python = [sys.executable, PYTHON / "examples/reply.py"]
    commands = ([rust], python) if group else (python, [rust])
    env = dict(os.environ, CHAT_BOT_URL=url, CHAT_BOT_TOKEN=token, PYTHONPATH=str(PYTHON))
    args = ["--offset", str(message_id)]
    if group:
        args.append("--all")
    for command in commands:
        proc = await asyncio.create_subprocess_exec(
            *command, *args, env=env, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE,
        )
        try:
            output, error = await asyncio.wait_for(proc.communicate(), 35)
        finally:
            if proc.returncode is None:
                proc.kill()
                await proc.wait()
        assert token.encode() not in output + error
        assert proc.returncode == 0, (command, error[:200])
        assert int(output) == message_id + 1
    rows = (await owner.ok("get_messages", conversation=room))["messages"]
    replies = [m for m in rows if (m.get("reply") or {}).get("id") == message_id]
    assert len(replies) == 1 and replies[0]["text"] == "处理完成", replies


async def attachments(bot, owner, peer, room, reply_to, root):
    from isolated import begin, put

    payload = bytes(range(256)) * 1025
    for upload, name, data in ((bot.file, "报告.bin", payload), (bot.photo, "preview.png", b"\x89PNG\r\n\x1a\nimage")):
        path = root / name
        path.write_bytes(data)
        fields = dict(caption="附件说明", conversation=room, reply_to=reply_to, key=path.suffix)
        result = upload(path, **fields)
        assert result == upload(path, **fields)
        resource = await owner.ok("get_attachment", conversation=room, message=result["message_id"])
        with urllib.request.urlopen(resource["url"], timeout=10) as response:
            assert response.read() == data
    grant = await begin(peer, room, 80, payload)
    await peer.ok("confirm_attachment", upload=80, number=1, etag=put(grant["url"], payload))
    incoming = await peer.ok("finish_attachment", upload=80, caption="@sdk_bot 附件")
    item = bot.receive(scope="all", offset=incoming["id"])["updates"][0]
    link = bot.get_file(item["message"]["id"])
    assert link["checksum"] == item["message"]["attachment"]["checksum"] == hashlib.sha256(payload).hexdigest()
    with urllib.request.urlopen(link["url"], timeout=10) as response:
        assert response.read() == payload
    print("PASS Python Bot SDK photo, streamed document and getFile")


async def run(root, storage=None):
    async with fixture(storage=storage) as (_, _, owner, peer, _, _):
        url = f"http://127.0.0.1:{owner.ws.remote_address[1]}"
        created = await owner.ok("create_bot", name="SDK")
        token = created["token"]
        bot = Bot(url, token)
        assert bot.me()["bot"] == created["bot"]
        private = created["bot"]["conversation"]
        group = (await owner.ok("create_group", title="SDK 测试", members=[2]))["conversation"]
        try:
            bot.send("无权限", conversation=group)
        except BotError as error:
            assert error.status == 403 and error.code == "bot_permission_denied"
        else:
            raise AssertionError("未授权的群组发送成功")
        await owner.ok("set_bot_binding", bot_id=created["bot"]["id"], conversation=group, alias="sdk_bot",
                       can_send=True, can_receive=True, can_upload=True)
        bot.typing(True, conversation=group)
        bot.typing(False, conversation=group)
        direct = await owner.ok("send_message", conversation=private, client_id=11, text="开始")
        mention = await peer.ok("send_message", conversation=group, client_id=21, text="@sdk_bot 开始")
        assert not bot.receive(offset=direct["id"] + 1)["updates"]
        await examples(url, token, owner, private, direct["id"], False)
        await examples(url, token, owner, group, mention["id"], True)
        print("PASS Python and Rust Bot SDK examples, private/group routing, edit and shared replay")
        if storage:
            await attachments(bot, owner, peer, group, mention["id"], root)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        if os.getenv("SILO_BIN"):
            from isolated import Store

            with Store().node(root / "objects") as (_, settings):
                asyncio.run(run(root, settings))
        else:
            asyncio.run(run(root))
