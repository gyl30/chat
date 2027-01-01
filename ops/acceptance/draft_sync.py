import asyncio
from pathlib import Path
import sys
import tempfile
import time

from desktop import Desktop
from fixture import fixture

TEXT = "草稿 中\"文\\\n👩🏽‍💻"


def now():
    return int(time.time() * 1000)


def changed(client):
    found = [e["params"] for e in client.events if e.get("method") == "draft_changed"]
    client.events.clear()
    return found


async def server_draft(client, conversation):
    for draft in (await client.ok("get_drafts"))["drafts"]:
        if draft["conversation"] == conversation:
            return draft["text"]
    return None


async def desktop(probe, url, other, b, direct):
    with tempfile.TemporaryDirectory(prefix="chat-drafts-") as directory:
        ui = Desktop()
        await ui.start(probe, Path(directory), url)
        try:
            await ui.wait("select", lambda r: r["ok"], conv=direct)
            await other.ok("set_draft", conversation=direct, text="来自另一台设备", edited=now())
            await ui.wait("state", lambda r: r["draft"] == "来自另一台设备")
            await ui.call("draft", text="桌面改写")
            for _ in range(100):
                if await server_draft(other, direct) == "桌面改写":
                    break
                await asyncio.sleep(0.05)
            assert await server_draft(other, direct) == "桌面改写"
            await ui.call("send", text="桌面发出")
            for _ in range(100):
                if await server_draft(other, direct) == "":
                    break
                await asyncio.sleep(0.05)
            assert await server_draft(other, direct) == "", "sending clears the synced draft"
            elsewhere = (await b.ok("create_group", title="未打开", members=[1]))["conversation"]
            await other.ok("set_draft", conversation=elsewhere, text="切过去就能看到", edited=now())
            await ui.wait("select", lambda r: r["ok"], conv=elsewhere)
            await ui.wait("state", lambda r: r["draft"] == "切过去就能看到")
        finally:
            await ui.stop()


async def main(probe):
    async with fixture() as (db, login, a, b, direct, pid):
        other = await login("a", "e")
        await other.ok("get_drafts")
        changed(other)
        anchor = (await b.ok("send_message", conversation=direct, text="被回复", client_id=1))["id"]
        group = (await b.ok("create_group", title="草稿群", members=[1]))["conversation"]
        stranger = (await b.ok("send_message", conversation=group, text="别处", client_id=2))["id"]

        edited = now()
        saved = await a.ok("set_draft", conversation=direct, text=TEXT, reply_to=anchor, markdown=True, mention_all=False, edited=edited)
        assert saved == dict(conversation=direct, text=TEXT, reply_to=anchor, markdown=True, mention_all=False, edited=edited), saved
        listed = (await other.ok("get_drafts"))["drafts"]
        assert changed(other) == [saved], other.events
        assert listed == [saved], listed
        await a.ok("get_drafts")
        assert changed(a) == [saved], "the writer's own sessions also learn the stored draft"

        stale = await other.ok("set_draft", conversation=direct, text="离线旧稿", edited=edited - 1)
        assert stale == saved, stale
        await a.ok("get_drafts")
        assert changed(a) == [], "stale write must not be published"

        cleared = await other.ok("set_draft", conversation=direct, text="", edited=edited + 1)
        assert cleared == dict(conversation=direct, text="", reply_to=0, markdown=False, mention_all=False, edited=edited + 1), cleared
        await a.ok("get_drafts")
        assert changed(a) == [cleared]
        await other.ok("get_drafts")
        changed(other)
        assert (await a.ok("get_drafts"))["drafts"] == [cleared]
        assert (await other.ok("set_draft", conversation=direct, text="旧于清空", edited=edited))["text"] == ""

        ahead = now() + 3_600_000
        clamped = await a.ok("set_draft", conversation=group, text="未来时钟", reply_to=anchor, edited=ahead)
        assert clamped["edited"] <= now() and clamped["reply_to"] == 0, clamped
        later = await other.ok("set_draft", conversation=group, text="正常时钟", reply_to=stranger, edited=now() + 1000)
        assert later["text"] == "正常时钟" and later["reply_to"] == stranger, later

        assert (await b.ok("get_drafts"))["drafts"] == []
        denied = await b.ask("set_draft", conversation=10**9, text="x", edited=now())
        assert denied["error"]["code"] != -32602 and denied["error"]["message"] == "Conversation unavailable", denied
        for params in (
            dict(conversation=direct, text="x"),
            dict(conversation=direct, text="x", edited=0),
            dict(conversation=direct, text="x", edited=now(), reply_to=-1),
            dict(conversation=direct, text="a\0b", edited=now()),
            dict(conversation=0, text="x", edited=now()),
            dict(conversation=direct, text="x", edited=now(), extra=1),
        ):
            rejected = await a.ask("set_draft", **params)
            assert rejected["error"]["code"] == -32602, (params, rejected)

        await b.ok("set_draft", conversation=group, text="b 的草稿", edited=now())
        await a.ok("leave_group", conversation=group)
        assert [d["conversation"] for d in (await a.ok("get_drafts"))["drafts"]] == [direct]
        assert [d["conversation"] for d in (await b.ok("get_drafts"))["drafts"]] == [group]
        if probe:
            host, port = a.ws.remote_address[:2]
            await desktop(probe, f"ws://{host}:{port}/ws", other, b, direct)
    print("PASS drafts sync across devices with last-edit-wins, tombstones, clamped clocks, reply validation and membership cleanup", flush=True)


if __name__ == "__main__":
    asyncio.run(main(sys.argv[1] if len(sys.argv) > 1 else None))
