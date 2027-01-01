from desktop import until


async def check_poll(reader, writer, group, win, click, type_text, xdo, capture, gate):
    await click((364, 734))
    await click((405, 690))
    await type_text("When?")
    xdo("key", "Tab")
    await type_text("9,30|10")
    xdo("key", "Tab")
    await type_text("11,00")
    xdo("mousemove", "--window", win, 419, 298, "mousedown", 1, "sleep", 0.15,
        "mousemove", "--window", win, 419, 330, "sleep", 0.15,
        "mousemove", "--window", win, 419, 362, "sleep", 0.15, "mouseup", 1)
    await click((756, 597))
    await capture("poll-form")
    await click((764, 669))

    async def posted():
        rows = (await writer.ok("get_messages", conversation=group))["messages"]
        return next((m for m in rows if m.get("content") == "poll"), None)

    poll = await until(posted, "另一名成员未收到投票")
    assert poll["poll"]["multiple"]
    assert [o["label"] for o in poll["poll"]["options"]] == ["11,00", "9,30|10"]
    await capture("poll-posted")

    def votes():
        return [m["params"]["choices"] for m in gate.messages if m.get("method") == "vote_poll"]

    async def selection():
        rows = (await reader.ok("get_messages", conversation=group))["messages"]
        return next(m["poll"]["selection"] for m in rows if m["id"] == poll["id"])

    await click((870, 374))
    await click((870, 415))
    await capture("poll-choices")
    assert not votes() and await selection() == 0, "多选尚未确认就提交了投票"
    await click((925, 461))
    await until(selection, "其他设备未收到多选结果")
    await capture("poll-voted")
    assert votes() == [3] and await selection() == 3
    xdo("mousemove", "--window", win, 1040, 318, "click", 3)
    await capture("poll-menu")
    await click((1115, 461))

    async def retracted():
        return await selection() == 0

    await until(retracted, "未撤回多选投票")
    assert votes() == [3, 0]
    print("PASS 拖动排序、保留选项标点、多选一次提交、跨设备读回和撤回")
