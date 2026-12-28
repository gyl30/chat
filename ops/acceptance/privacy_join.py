import asyncio
from contextlib import AsyncExitStack
from pathlib import Path
import sys
import tempfile

from desktop import Desktop, until
from isolated import chat, login


async def befriend(a, b, uid_a, uid_b):
    await a.ok("send_friend_request", user=uid_b)
    await b.ok("respond_friend_request", user=uid_a, accept=True)


async def presence_cases(url, a, b):
    async with AsyncExitStack() as session:
        c = await login(session, url, "c", "c", True)
        await befriend(a, c, 1, 3)
        await befriend(b, c, 2, 3)
        listed = (await a.ok("get_presence"))["users"]
        assert listed and all(set(u) == {"user", "online"} for u in listed), listed
        assert {u["user"]: u["online"] for u in listed} == {2: True, 3: True}, listed
    seen = []

    async def offline():
        await a.ok("get_presence")
        seen.extend(e for e in a.events if e.get("method") == "presence")
        a.events.clear()
        return any(e["params"] == {"user": 3, "online": False} for e in seen)

    await until(offline, "offline presence without last seen")
    assert all(set(e["params"]) == {"user", "online"} for e in seen), seen
    listed = (await a.ok("get_presence"))["users"]
    assert {u["user"]: u["online"] for u in listed} == {2: True, 3: False}, listed
    print("PASS presence carries no last-seen time", flush=True)


async def join_cases(ui, b, group):
    token = (await b.ok("create_group_invite", conversation=group))["token"]
    await ui.call("group_membership", openJoin=True)
    await ui.wait("group_membership", lambda r: r["joinOpen"])

    typed = await ui.call("group_membership", invite="abc", submit=False)
    assert typed["joinTyped"] == "" and typed["joinEnabled"], typed
    tried = await ui.call("group_membership", invite="abc")
    assert tried["joinSubmitted"] and tried["joinProblem"] == "无效的邀请码", tried

    retyped = await ui.call("group_membership", invite="2222-2222", submit=False)
    assert retyped["joinTyped"] == "" and retyped["joinProblem"] == "", retyped
    missing = await ui.call("group_membership", invite="2222-2222")
    assert missing["joinSubmitted"], missing
    missing = await ui.wait("group_membership", lambda r: r.get("joinProblem"))
    assert missing["joinOpen"] and missing["joinProblem"] == "无效的邀请码", missing
    print("PASS join dialog validates only on submit and reports invalid invites", flush=True)

    joined = await ui.call("group_membership", invite=token)
    assert joined["joinSubmitted"], joined
    await ui.wait("group_membership", lambda r: not r["joinOpen"])
    await ui.wait("select", lambda r: r["ok"], conv=group)
    print("PASS valid invite joins and closes the dialog", flush=True)


async def run(root, probe):
    env = dict(
        CHAT_S3_ENDPOINT="127.0.0.1:1",
        CHAT_S3_BUCKET="isolated",
        CHAT_S3_ACCESS_KEY="test",
        CHAT_S3_SECRET_KEY="isolated",
        CHAT_S3_HTTPS="0",
    )
    with chat(root / "privacy.sqlite3", env) as url:
        async with AsyncExitStack() as stack:
            a = await login(stack, url, "a", "a", True)
            b = await login(stack, url, "b", "b", True)
            await befriend(a, b, 1, 2)
            await presence_cases(url, a, b)
            group = (await b.ok("create_group", title="隐私群", members=[3]))["conversation"]
            ui = Desktop()
            await ui.start(probe, root, url)
            stack.push_async_callback(ui.stop)
            await join_cases(ui, b, group)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-privacy-join-") as tmp:
        asyncio.run(run(Path(tmp), sys.argv[1]))
