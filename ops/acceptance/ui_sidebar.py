import asyncio

from desktop import until


async def check_search(writer, direct, group, controls, click, type_text, xdo, capture, gate):
    messages = await seed_navigation(writer, direct)
    await writer.ok("send_message", conversation=group, client_id=9120, text="oldfind")
    match = await writer.ok("send_message", conversation=direct, client_id=9121, text="quickfind")
    await writer.ok("send_message", conversation=direct, client_id=9122, text="latest message")
    gate.hold.add("search_all_messages")
    await click((150, controls.directory[1]))
    await type_text("oldfind")
    await gate.caught("search_all_messages")
    xdo("key", "ctrl+a")
    await type_text("quickfind")
    await gate.release("search_all_messages")

    def searched():
        return any(r["method"] == "search_all_messages" and r["params"].get("query") == "quickfind"
                   for r in gate.messages)

    await until(searched, "未查询新的全文关键词")
    await capture("quick-search")
    start = len(gate.messages)
    xdo("key", "Return")

    def located():
        return [r["params"] for r in gate.messages[start:] if r["method"] == "get_messages"]

    requests = await until(located, "回车未定位到消息")
    assert requests[0]["conversation"] == direct and requests[0]["around"] == match["id"], requests
    await capture("quick-located")
    print("PASS 侧栏跨会话全文检索、忽略旧结果、回车定位非末条消息")
    await check_navigation(messages, direct, type_text, xdo, gate, capture)
    print("PASS 新会话限定搜索、跨页 F3 和 Shift+F3、首尾不回绕")


async def seed_navigation(writer, room):
    messages = []
    gap_beyond_cache = 350
    for i in range(52):
        row = await writer.ok("send_message", conversation=room, client_id=9200 + i, text=f"findnav {i}")
        messages.append(row["id"])
        for j in range(gap_beyond_cache if i < 3 else 0):
            await writer.ok("send_message", conversation=room, client_id=9300 + gap_beyond_cache * i + j, text="other")
    return messages[::-1]


async def check_navigation(messages, room, type_text, xdo, gate, capture):
    await asyncio.sleep(.6)
    start = len(gate.messages)

    def calls(method):
        return [r["params"] for r in gate.messages[start:] if r["method"] == method]

    async def locate(key, index):
        previous = len(calls("get_messages"))
        xdo("key", key)
        expected = {"conversation": room, "around": messages[index]}
        await until(lambda: any(expected.items() <= call.items() for call in calls("get_messages")[previous:]),
                    "未定位消息")
        await asyncio.sleep(.35)

    async def check_boundary(key):
        previous = len(calls("get_messages"))
        xdo("key", key)
        await asyncio.sleep(.4)
        assert len(calls("get_messages")) == previous, f"{key} 在结果边界发生回绕"

    xdo("key", "ctrl+f")
    await asyncio.sleep(.3)
    await type_text("findnav")
    await until(lambda: calls("search_all_messages"), "未搜索当前会话")
    first = calls("search_all_messages")[-1]
    assert first["conversation"] == room and first["query"] == "findnav", first
    await asyncio.sleep(.5)
    await capture("scoped")
    await check_boundary("shift+F3")
    for _ in range(5):
        xdo("key", "--delay", 145, *(["Down"] * 10))
    await capture("selected")
    await until(lambda: len(calls("search_all_messages")) >= 2, "滚动到末尾未加载下一页")
    assert calls("search_all_messages")[-1].get("before") == messages[49]
    await asyncio.sleep(.5)
    await locate("Return", 49)
    await locate("F3", 50)
    await locate("shift+F3", 49)
    await locate("F3", 50)
    await locate("F3", 51)
    await check_boundary("F3")


async def check_posting(writer, reader, direct, controls, click, type_text, xdo, capture, gate, requested):
    await click((150, controls.directory[1]))
    await type_text("A")
    xdo("key", "Return")
    await until(lambda: requested("get_messages", direct), "未进入私聊")
    await click(controls.composer)
    await type_text("draft")

    async def block(enabled):
        gate.hold.add("blocks_changed")
        await reader.ok("block_user" if enabled else "unblock_user", user=1)
        await gate.caught("blocks_changed")
        await gate.release("blocks_changed")
        await capture("blocked" if enabled else "unblocked")

    await block(True)
    start = len(gate.messages)
    await click(controls.composer)
    await type_text("blocked")
    xdo("key", "Return")
    await asyncio.sleep(.4)
    assert not requested("send_message", start=start), "拉黑后仍发出了消息"
    await block(False)
    await click(controls.composer)
    xdo("key", "Return")

    async def received():
        rows = (await writer.ok("get_messages", conversation=direct))["messages"]
        return [m["text"] for m in rows if m["from"] == 2]

    sent = await until(received, "解除后未恢复发送")
    assert sent == ["draft"], sent
    print("PASS 跨设备拉黑、禁止发送、解除后恢复原草稿并发送")
