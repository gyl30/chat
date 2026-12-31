import asyncio
from pathlib import Path
import sys
import tempfile

from desktop import Desktop
from fixture import fixture


async def directory(ui):
    await ui.call("channels", open=True)
    return await ui.wait("channels", lambda r: r.get("open"))


async def remove(ui, action):
    await ui.call("channels", details=True)
    await ui.wait("channels", lambda r: r.get("remove") == action)
    await ui.call("channels", channelLeaveButton=True)
    await ui.wait("confirm", lambda r: r.get("open"))
    await ui.wait("state", lambda r: r["conv"] == 0)


async def publish_keys(ui, owner, channel):
    await ui.call("channels", details=True)
    await ui.wait("channels", lambda r: r.get("canManageKeys"))
    await ui.call("channels", channelKeysButton=True)
    await ui.wait("publish_keys", lambda r: r.get("canCreate"), name="CI")
    await ui.call("publish_keys", createPublishKey=True)
    await ui.wait("publish_keys", lambda r: r.get("canCopy") and r["count"] == 1)
    keys = (await owner.ok("list_publish_keys", conversation=channel))["keys"]
    assert [key["name"] for key in keys] == ["CI"]
    await ui.call("publish_keys", copyPublishKey=True)
    await ui.wait("publish_keys", lambda r: not r["canCopy"] and r["canRevoke"], row=0)
    await ui.call("publish_keys", close=True)
    await ui.wait("publish_keys", lambda r: not r["open"])
    await ui.call("channels", channelKeysButton=True)
    reopened = await ui.wait("publish_keys", lambda r: r.get("canRevoke"), row=0)
    assert not reopened["canCopy"] and reopened["count"] == 1
    await ui.call("publish_keys", revokePublishKey=True)
    await ui.wait("confirm", lambda r: r.get("open"))
    await ui.wait("publish_keys", lambda r: r.get("count") == 0)
    assert not (await owner.ok("list_publish_keys", conversation=channel))["keys"]
    await ui.call("publish_keys", close=True)
    await ui.wait("publish_keys", lambda r: not r["open"])
    await ui.call("channels", close=True)
    await ui.wait("channels", lambda r: not r.get("open"))


async def run(root, probe):
    async with fixture() as (_, _, a, b, _, _):
        url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
        owner, reader = Desktop(), Desktop()
        await owner.start(probe, root / "a", url)
        try:
            await reader.start(probe, root / "b", url, user="b", user_id=2)
            try:
                await directory(owner)
                await owner.call("channels", channelCreateButton=True)
                await owner.wait("channels", lambda r: r.get("prompt"))
                await owner.call("channels", title="产品更新")
                opened = await owner.wait("state", lambda r: r["conv"] > 0 and r["enabled"])
                channel = opened["conv"]
                await publish_keys(owner, a, channel)
                assert (await owner.call("send", text="发布说明"))["enabled"]
                await owner.wait("state", lambda r: any(m["id"] > 0 and m["text"] == "发布说明" for m in r["rows"]))
                assert not (await b.ok("list_channels", query="产品更新"))["channels"][0]["subscribed"]
                for number in range(20):
                    await a.ok("create_channel", title=f"资讯 {number}")
                await directory(reader)
                await reader.wait("channels", lambda r: r.get("enabled") and len(r["rows"]) == 20)
                await reader.call("channels", channelMoreButton=True)
                await reader.wait("channels", lambda r: len(r.get("rows", [])) == 21 and "产品更新" in r["rows"][-1])
                await reader.call("channels", query="更新")
                await reader.wait(
                    "channels", lambda r: r.get("enabled") and len(r["rows"]) == 1 and "产品更新" in r["rows"][0]
                )
                await reader.call("channels", activate=True)
                preview = await reader.wait("channels", lambda r: "@a" in r.get("status", ""))
                assert f"@channel_{channel}" in preview["status"] and "@a" in preview["rows"][0]
                assert not preview["canManageKeys"]
                assert not (await b.ok("list_channels", query="产品更新"))["channels"][0]["subscribed"]
                await reader.call("channels", channelOpenButton=True)
                state = await reader.wait(
                    "state", lambda r: r["conv"] == channel and any(m["text"] == "发布说明" for m in r["rows"])
                )
                assert not state["enabled"] and "仅频道所有者" in state["speech"], state
                assert not (await reader.call("channels"))["editorVisible"]
                assert (await owner.call("send", text="第二条"))["enabled"]
                await reader.wait("state", lambda r: any(m["text"] == "第二条" for m in r["rows"]))
                await remove(reader, "退订")
                assert not (await b.ok("list_channels", query="产品更新"))["channels"][0]["subscribed"]
                await remove(owner, "删除频道")
                assert not (await a.ok("list_channels", query="产品更新"))["channels"]
                print("PASS Qt channel creation, publish keys, publishing, search, subscription, read-only history, delivery, unsubscribe and deletion")
            finally:
                await reader.stop()
        finally:
            await owner.stop()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-qt-channels-") as directory_name:
        asyncio.run(run(Path(directory_name), sys.argv[1]))
