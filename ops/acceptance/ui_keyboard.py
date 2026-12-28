from desktop import until


async def check_keyboard(name, writer, group, controls, click, type_text, xdo, capture, gate):
    def calls(method):
        return [m["params"] for m in gate.messages if m.get("method") == method]

    async def messages():
        return (await writer.ok("get_messages", conversation=group))["messages"]

    await click(controls.composer)
    await type_text("sent")
    xdo("key", "Return")
    await until(lambda: calls("send_message"), "没有发送原消息")
    await capture("sent")
    original = (await messages())[-1]
    assert original["text"] == "sent"
    await click(controls.composer)
    xdo("key", "Up")
    await capture("edit-last")
    editor = {
        "cxx-qt": (145, 197), "egui": (100, 142), "gpui": (124, 163),
        "gtk": (120, 168), "slint": (108, 158), "dioxus": (130, 188),
        "tauri": (130, 188),
    }
    if name != "iced":
        await click((500, editor[name][0]))
    xdo("key", "ctrl+a")
    await type_text("edited")
    if name == "iced":
        xdo("key", "Return")
    else:
        await click((500, editor[name][1]))
    await until(lambda: calls("edit_message"), "没有发出编辑请求")
    await capture("edited")
    edited = (await messages())[-1]
    assert edited["id"] == original["id"] and edited["text"] == "edited"
    await click(controls.composer)
    await type_text("draft")
    xdo("key", "Escape")
    await capture("closed")
    await type_text("edited")
    await until(lambda: any(p.get("query") == "edited" for p in calls("search_all_messages")),
                "退出会话后未聚焦搜索框")
    xdo("key", "Escape")
    await capture("cleared")
    before = len(calls("get_messages"))
    await click(controls.group)
    await until(lambda: len(calls("get_messages")) > before, "无法重新打开会话")
    await capture("reopened")
    await click(controls.composer)
    xdo("key", "Return")
    await until(lambda: len(calls("send_message")) == 2, "会话草稿未恢复")

    async def sent():
        return (await messages())[-1]["text"] == "draft"

    await until(sent, "其他成员没有收到恢复后的草稿")
    print(f"PASS {name} 向上键编辑、退出会话、搜索焦点和草稿恢复")


async def check_reply(name, win, writer, group, controls, click, type_text, xdo, capture):
    first = (await writer.ok("get_messages", conversation=group))["messages"][0]
    y = {
        "iced": 188, "egui": 207, "slint": 204, "gtk": 234, "gpui": 208,
        "cxx-qt": 187, "tauri": 232, "dioxus": 232,
    }[name]

    async def select(stage):
        xdo("mousemove", "--window", win, 436, y, "click", "--repeat", "2", "--delay", "90", "1")
        await capture(stage)

    await click(controls.composer)
    await type_text("draft")
    await select("reply")
    xdo("key", "Escape")
    await capture("cancel")
    await select("reselected")
    await type_text("reply")
    xdo("key", "Return")

    async def sent():
        rows = (await writer.ok("get_messages", conversation=group))["messages"]
        return rows[-1] if len(rows) > 3 else None

    row = await until(sent, "未收到双击回复的消息")
    assert row["text"] == "draftreply" and row["reply"]["id"] == first["id"], row
    print(f"PASS {name} 双击回复、取消引用、保留草稿和对端读回")
