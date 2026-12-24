import asyncio
import json
import random
import sqlite3
import sys

from fixture import fixture

ALPHABET = [
    *"abcxyzABCXYZ0123456789 \n\t",
    "中", "文", "聊", "天", "測", "試",
    "😀", "👩‍💻", "🇨🇳", "é", "​", " ", "‮", "\u0001", "\u001f", '"', "\\", "/", "<", "&",
]


def random_text(rng, length):
    return "".join(rng.choice(ALPHABET) for _ in range(length)) or "x"


def fail(message, **context):
    raise AssertionError(f"{message} {json.dumps(context, ensure_ascii=False)[:600]}")


async def history_texts(client, conversation):
    texts = {}
    before = None
    while True:
        params = dict(conversation=conversation)
        if before is not None:
            params["before"] = before
        page = await client.ok("get_messages", **params)
        for m in page["messages"]:
            texts[m["id"]] = m
        if not page["has_more"] or not page["messages"]:
            return texts
        before = min(m["id"] for m in page["messages"])


async def text_round_trip(rng, a, b, conversation, client_ids):
    for _ in range(40):
        length = rng.choice([1, 2, 7, 160, 161, 1000, rng.randint(1, 4000), rng.randint(9000, 12000)])
        text = random_text(rng, length)
        client_id = next(client_ids)
        response = await a.ask("send_message", conversation=conversation, text=text, client_id=client_id)
        if "error" in response:
            if response["error"]["code"] != -32602:
                fail("超长或非法正文没有按参数错误拒绝", length=length, error=response["error"])
            await a.ok("get_conversations")
            continue
        message = response["result"]["id"]
        if response["result"]["text"] != text:
            fail("发送回执正文与原文不一致", length=length)
        seen = await history_texts(b, conversation)
        if seen[message]["text"] != text:
            fail("历史正文与原文不一致", length=length)
        replacement = random_text(rng, rng.choice([1, 161, rng.randint(1, 3000)]))
        edited = await a.ask("edit_message", conversation=conversation, message=message, text=replacement)
        if "error" in edited:
            if edited["error"]["code"] != -32602:
                fail("编辑正文没有按参数错误拒绝", error=edited["error"])
            continue
        seen = await history_texts(b, conversation)
        if seen[message]["text"] != replacement:
            fail("编辑后历史正文与新正文不一致", length=len(replacement))
    print("PASS properties: 正文经发送、编辑和历史读取逐字节保持")


async def repeated_delete(rng, a, b, conversation, client_ids):
    for _ in range(10):
        message = (await a.ok("send_message", conversation=conversation, text="撤回", client_id=next(client_ids)))["id"]
        await b.ok("get_conversations")
        b.events.clear()
        results = [await a.ask("delete_message", conversation=conversation, message=message) for _ in range(rng.randint(2, 4))]
        if any("error" in r for r in results):
            fail("重复撤回本人消息没有幂等成功", results=results)
        if len({json.dumps(r["result"], sort_keys=True) for r in results}) != 1:
            fail("重复撤回返回了不同的结果")
        await b.ok("get_conversations")
        updates = [e for e in b.events if e.get("method") == "message_updated" and e["params"]["id"] == message]
        if len(updates) != 1:
            fail("其他成员收到的撤回通知不是恰好一次", count=len(updates))
    print("PASS properties: 重复撤回只产生一次撤回通知")


async def search_pagination(rng, a, conversation, client_ids):
    needle = "针" + "".join(rng.choice("qwrtyp") for _ in range(3))
    expected = set()
    for _ in range(130):
        hit = rng.random() < 0.6
        body = random_text(rng, rng.randint(1, 30))
        if hit:
            cut = rng.randint(0, len(body))
            body = body[:cut] + rng.choice([needle, needle.upper()]) + body[cut:]
        message = (await a.ok("send_message", conversation=conversation, text=body, client_id=next(client_ids)))["id"]
        if hit:
            expected.add(message)
    for victim in rng.sample(sorted(expected), 5):
        await a.ok("delete_message", conversation=conversation, message=victim)
        expected.discard(victim)
    found = []
    before = None
    while True:
        params = dict(conversation=conversation, query=needle)
        if before is not None:
            params["before"] = before
        page = await a.ok("search_messages", **params)
        ids = [m["id"] for m in page["messages"]]
        if ids != sorted(ids):
            fail("搜索结果页内不是按编号递增", ids=ids)
        if found and ids and max(ids) >= min(found):
            fail("搜索下一页与上一页重叠或倒序", ids=ids)
        found += ids
        if not page["has_more"] or not ids:
            break
        before = ids[0]
    if len(found) != len(set(found)):
        fail("搜索分页出现重复结果")
    if set(found) != expected:
        fail("搜索分页结果集合不符", extra=sorted(set(found) - expected), missing=sorted(expected - set(found)))
    print(f"PASS properties: 搜索分页恰好返回 {len(expected)} 条命中，无重复、无遗漏")


async def concurrent_client_id(rng, login, db, conversation, client_ids):
    first = await login("a", "c")
    second = await login("a", "d")
    for _ in range(20):
        client_id = next(client_ids)
        text = random_text(rng, 20)
        responses = await asyncio.gather(
            first.ask("send_message", conversation=conversation, text=text, client_id=client_id),
            second.ask("send_message", conversation=conversation, text=text, client_id=client_id),
        )
        if any("error" in r for r in responses):
            fail("同一 client_id 并发发送出现错误", responses=responses)
        if responses[0]["result"]["id"] != responses[1]["result"]["id"]:
            fail("同一 client_id 并发发送得到不同消息")
        rows = sqlite3.connect(db).execute("SELECT count(*) FROM messages WHERE sender_id=1 AND client_id=?", (client_id,)).fetchone()[0]
        if rows != 1:
            fail("同一 client_id 并发发送写入了多条消息", rows=rows)
    print("PASS properties: 同一 client_id 并发发送只写入一条消息")


async def concurrent_votes(rng, login, db, b, conversation, client_ids):
    first = await login("a", "e")
    second = await login("a", "f")
    poll = (
        await b.ok(
            "send_message",
            conversation=conversation,
            text="并发投票",
            client_id=next(client_ids),
            poll_options=["甲", "乙", "丙"],
            poll_settings=dict(anonymous=False, multiple=True, correct=0, explanation=""),
        )
    )["id"]
    for _ in range(30):
        await asyncio.gather(
            first.ask("vote_poll", conversation=conversation, message=poll, choices=rng.randrange(8)),
            second.ask("vote_poll", conversation=conversation, message=poll, choices=rng.randrange(8)),
            b.ask("vote_poll", conversation=conversation, message=poll, choices=rng.randrange(8)),
        )
        state = (await b.ok("get_poll", conversation=conversation, message=poll))["summary"]
        rows = sqlite3.connect(db).execute("SELECT user, choices FROM poll_votes WHERE message=?", (poll,)).fetchall()
        tally = [sum(1 for _, c in rows if c & (1 << i)) for i in range(3)]
        if state["selection"] and [o["votes"] for o in state["options"]] != tally:
            fail("并发投票后票数与选票表不一致", server=state["options"], rows=rows)
        if state["participants"] != len(rows):
            fail("并发投票后参与人数与选票表不一致", participants=state["participants"], rows=rows)
        if any(c == 0 for _, c in rows):
            fail("选票表保留了空选择")
    print("PASS properties: 并发投票后票数、参与人数与选票表一致")


async def name_rules(rng, a):
    for method, reserved in (("create_conversation_folder", "未分组"), ("create_friend_group", "我的好友")):
        accepted = "".join(rng.choice("组名好友ab") for _ in range(32))
        for name in ("x" * 33, "好" * 33, reserved, " \u3000 ", ""):
            response = await a.ask(method, name=name)
            if response.get("error", {}).get("code") != -32602:
                fail("非法分组名没有按参数错误拒绝", method=method, name=name, response=response)
        if "error" in await a.ask(method, name=accepted):
            fail("32 个字符的分组名被拒绝", method=method, name=accepted)
    print("PASS properties: 超长、空白和保留分组名按参数错误拒绝，32 个字符可用")


DIRECTIONAL = ["\u061c", "\u200e", "\u200f", "\u202a", "\u202b", "\u202c", "\u202d", "\u202e", "\u2066", "\u2067", "\u2068", "\u2069"]


async def directional_rules(rng, a, direct, client_ids):
    for _ in range(12):
        mark = rng.choice(DIRECTIONAL)
        cases = (
            ("begin_attachment", dict(conversation=direct, client_id=next(client_ids), size=1, filename=f"invoice{mark}gpj.exe",
                                      media_type="application/octet-stream", checksum="0" * 64)),
            ("set_user_profile", dict(nickname=f"admin{mark}", signature="")),
            ("set_friend_remark", dict(user=2, remark=f"r{mark}")),
            ("create_friend_group", dict(name=f"g{mark}")),
            ("create_conversation_folder", dict(name=f"f{mark}")),
            ("create_group", dict(title=f"t{mark}", members=[2])),
        )
        for method, params in cases:
            response = await a.ask(method, **params)
            if response.get("error", {}).get("code") != -32602:
                fail("名称中的方向控制字符没有按参数错误拒绝", method=method, mark=hex(ord(mark)), response=response)
    body = "".join(rng.choice(DIRECTIONAL + ["ab", "عربي"]) for _ in range(40))
    sent = await a.ok("send_message", conversation=direct, text=body, client_id=next(client_ids))
    if sent["text"] != body:
        fail("正文中的方向控制字符没有原样保留")
    print("PASS properties: 文件名、昵称、备注、分组、文件夹与群名拒绝方向控制字符，正文原样保留")


async def group_text_rules(rng, a, group):
    wide = "".join(rng.choice("群简介ab") for _ in range(256))
    cases = (
        ("set_group_description", wide, True),
        ("set_group_description", wide + "x", False),
        ("set_group_announcement", "公" * 1365 + "a", True),
        ("set_group_announcement", "公" * 1366, False),
        ("set_group_announcement", "a\u0000b", False),
    )
    for method, text, accepted in cases:
        response = await a.ask(method, conversation=group, text=text)
        if ("error" not in response) != accepted or (not accepted and response["error"]["code"] != -32602):
            fail("群简介或公告的长度规则不一致", method=method, length=len(text), response=response)
    print("PASS properties: 群简介 256 个字符、公告 4096 字节为界，越界按参数错误拒绝")


async def main(seed):
    rng = random.Random(seed)
    client_ids = iter(range(10_000, 1_000_000))
    async with fixture() as (db, login, a, b, direct, _):
        group = (await a.ok("create_group", title="属性", members=[2]))["conversation"]
        await text_round_trip(rng, a, b, direct, client_ids)
        await repeated_delete(rng, a, b, group, client_ids)
        await search_pagination(rng, a, direct, client_ids)
        await concurrent_client_id(rng, login, db, group, client_ids)
        await concurrent_votes(rng, login, db, b, group, client_ids)
        await name_rules(rng, a)
        await directional_rules(rng, a, direct, client_ids)
        await group_text_rules(rng, a, group)


if __name__ == "__main__":
    asyncio.run(main(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
