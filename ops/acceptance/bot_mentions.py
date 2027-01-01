import asyncio
import itertools
import json
import os
import sys

from bots import get
from channel_post import post
from fixture import restartable_fixture


class Agent:
    def __init__(self, root, api, issued, group, name, session):
        self.api = api
        self.token = issued["token"]
        self.id = issued["bot"]["id"]
        self.config = root / f"{name}.json"
        self.state = root / f"{name}.state"
        self.config.write_text(json.dumps({
            "state": str(self.state), "offset": 0, "default": "work", "report_state": True,
            "roles": {"beta": "review"},
            "sessions": {"work": session, "review": {"program": "/bin/cat", "require_approval": True}},
            "groups": {str(group): {"users": [2], "sessions": ["work", "review"]}},
        }))

    def inbox(self):
        updates = get(self.api + "/api/v1/bot/getUpdates?scope=all", self.token)["updates"]
        return [u["message"] for u in updates]

    def tasks(self):
        return json.loads(self.state.read_text())["queue"]["tasks"]

    async def once(self):
        proc = await asyncio.create_subprocess_exec(
            os.environ.get("CHAT_BOT_BIN", "target/debug/chat-bot"), "bridge", self.config, "--once",
            env=dict(os.environ, CHAT_BOT_URL=self.api, CHAT_BOT_TOKEN=self.token),
        )
        try:
            assert await asyncio.wait_for(proc.wait(), 150) == 0
        finally:
            if proc.returncode is None:
                proc.kill()
                await proc.wait()


async def bind(owner, root, group, name, session):
    api = f"http://127.0.0.1:{owner.ws.remote_address[1]}"
    issued = await owner.ok("create_bot", name=name)
    await owner.ok("set_bot_binding", conversation=group, alias=name, bot_id=issued["bot"]["id"],
                   can_send=True, can_upload=False, can_receive=True)
    return Agent(root, api, issued, group, name, session)


async def replies(client, group, task):
    history = (await client.ok("get_messages", conversation=group))["messages"]
    return [(m["from"], m["text"].strip()) for m in history if (m.get("reply") or {}).get("id") == task]


async def group_case(scenario):
    async with restartable_fixture() as ((db, login, owner, peer, _, _), restart):
        group = (await owner.ok("create_group", title="协作", members=[2]))["conversation"]
        alpha, beta, lead = [await bind(owner, db.parent, group, name, {"program": "/bin/cat"})
                             for name in ("alpha", "beta", "lead")]
        ids = itertools.count(1)

        async def send(text, reply=None, other=False):
            client = owner if other else peer
            result = await client.ok("send_message", conversation=group, text=text, client_id=next(ids),
                                     **({"reply_to": reply} if reply else {}))
            return result["id"]

        async def switch():
            nonlocal owner, peer
            await restart(os.getenv("CHAT_RESTART_SERVER"))
            owner, peer = await login("a", "a"), await login("b", "b")
            return owner, peer

        await scenario(alpha, beta, lead, owner, peer, group, send, switch)


async def collaborate(alpha, beta, lead, owner, peer, group, send, switch):
    task = await send("@alpha @beta @lead /auto lead 分头检查")
    await lead.once()
    assert not await replies(peer, group, task)
    await alpha.once()
    await lead.once()
    assert await replies(peer, group, task) == [(alpha.id, "分头检查")]
    owner, peer = await switch()
    await beta.once()
    await lead.once()
    await lead.once()
    answers = await replies(peer, group, task)
    assert len(answers) == 3, answers
    result = dict(answers)[lead.id]
    assert "最终答复" in result and all(f'"alias":"{n}"' in result for n in ("alpha", "beta")), result

    reference = post(beta.api + "/api/v1/bot/sendMessage", beta.token, dict(text="引用"), conversation=group)

    def program(value):
        config = json.loads(alpha.config.read_text())
        config["sessions"]["work"] = value
        alpha.config.write_text(json.dumps(config))

    for action in ("continue", "retry"):
        if action == "continue":
            program(dict(program=sys.executable, adapter="json",
                         args=["-c", "import json;print(json.dumps(dict(text='请补充',waiting=True)))"]))
        else:
            program(dict(program="/bin/false"))
        task = await send("@alpha @lead /auto lead 校验", reference)
        await asyncio.gather(alpha.once(), beta.once())
        await lead.once()
        rows = await replies(peer, group, task)
        assert len(rows) == 1 and rows[0][0] == alpha.id, rows
        program(dict(program="/bin/cat", require_approval=True))
        extra = " 已补充" if action == "continue" else ""
        follow = await send(f"@alpha /{action} {task}{extra}")
        await alpha.once()
        await lead.once()
        assert all(sender != lead.id for sender, _ in await replies(peer, group, task))
        private = next(b["conversation"] for b in (await owner.ok("list_bots"))["bots"] if b["id"] == alpha.id)
        await owner.ok("send_message", conversation=private, client_id=1000+follow, text=f"/approve {follow}")
        await alpha.once()
        await lead.once()
        result = dict(await replies(peer, group, task))[lead.id]
        assert "请补充" not in result and ("已补充" if action == "continue" else "校验") in result, result

    program(dict(program="/bin/cat"))

    async def local(command):
        mid = await send("@alpha " + command)
        await alpha.once()
        [(author, text)] = await replies(peer, group, mid)
        assert author == alpha.id
        return text

    assert "设计" in await local("/new 设计")
    assert "当前上下文：设计" in await local("/contexts")
    named = await send("@alpha 上下文内任务")
    await alpha.once()
    assert "main" in await local("/switch main")
    assert "已移除" in await local("/forget 设计")
    assert "未找到" in await local("/switch 设计")
    assert "已移除" in await local(f"/continue {named} 不得复用已移除的线程")
    print("PASS 自动汇总跨重启、跨服务端和上下文切换")


async def exercise(alpha, beta, lead, owner, peer, group, send, switch):
    for line in ("@alpha2 @betax", "转发 @beta", "/handoff 1 @alpha @beta"):
        await send(line)
    original = await send("@ALPHA，@beta、@alpha：独立复核")
    for agent in (alpha, beta):
        assert [(m["id"], m["mentions"]) for m in agent.inbox()] == [(original, ["alpha", "beta"])]
    assert not lead.inbox()
    await asyncio.gather(alpha.once(), beta.once())
    expected = [(alpha.id, "独立复核"), (beta.id, "独立复核")]
    actual = await replies(peer, group, original)
    assert sorted(actual) == expected, actual
    entries = (await owner.ok("agent_inbox"))["entries"]
    assert sorted((e["bot_id"], e["task"]) for e in entries) == [(alpha.id, original), (beta.id, original)]
    owner, peer = await switch()
    await asyncio.gather(alpha.once(), beta.once())
    assert sorted(await replies(peer, group, original)) == expected
    for agent in (alpha, beta):
        assert [(t["id"], t["session"]) for t in agent.tasks()] == [(original, "work")]

    await send("@lead /summary", original, other=True)
    assert lead.inbox()[-1]["context"] is None
    await send("无关消息", original)
    summary = await send("@lead /summary 归纳分歧", original)
    context = lead.inbox()[-1]["context"]
    assert context["id"] == original
    assert [(a["alias"], a["text"].strip()) for a in context["answers"]] == [
        ("alpha", "独立复核"), ("beta", "独立复核")]
    await lead.once()
    assert "归纳分歧" in (await replies(peer, group, summary))[0][1]
    takeover = await send("@lead /takeover 给出下一步", original)
    await lead.once()
    assert "给出下一步" in (await replies(peer, group, takeover))[0][1]
    assert [t["parent"] for t in lead.tasks()] == [original, original]

    local = await send("@alpha /role beta 本地复核")
    await alpha.once()
    task = alpha.tasks()[-1]
    assert (task["id"], task["session"], task["phase"]) == (local, "review", "PendingApproval")
    await send(f"@alpha /handoff {original} @beta 继续")
    assert [m["id"] for m in beta.inbox()] == [original]
    repeated = await send("@beta @BETA 校验")
    inline = await send("请 @alpha 和 @beta 核对")
    assert [m["id"] for m in beta.inbox()] == [original, repeated, inline]
    assert alpha.inbox()[-1]["id"] == inline
    post(alpha.api + "/api/v1/bot/sendMessage", alpha.token, dict(text="@beta @lead 无需处理"),
         conversation=group)
    assert beta.inbox()[-1]["id"] == inline and lead.inbox()[-1]["id"] == takeover
    long_task = await send("@alpha " + "长" * 2050)
    endpoint = alpha.api + "/api/v1/bot/sendMessage"
    post(endpoint, alpha.token, dict(text="草稿", reply_to=long_task), conversation=group)
    post(endpoint, alpha.token, dict(text="答" * 1025, reply_to=long_task), conversation=group)
    await send("@lead /summary", long_task)
    post(endpoint, alpha.token, dict(text="后续", reply_to=long_task), conversation=group)
    context = lead.inbox()[-1]["context"]
    assert context["truncated"] == 1 and len(context["text"]) == 2048
    assert context["answers"] == [dict(alias="alpha", text="答" * 1024, truncated=1)]
    await send("@newname 绑定前")
    await owner.ok("set_bot_binding", conversation=group, alias="newname", bot_id=lead.id,
                   can_send=True, can_upload=False, can_receive=True)
    await send("@newname /summary", original)
    messages = lead.inbox()
    assert len(messages) == 1 and messages[0]["context"] is None
    print("PASS 多 Agent 群任务、切换去重、汇总、交接与本地角色隔离")


if __name__ == "__main__":
    asyncio.run(group_case(collaborate))
    asyncio.run(group_case(exercise))
