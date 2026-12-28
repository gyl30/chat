from desktop import until


async def check_compose(mode, writer, group, requested, type_text, xdo, capture):
    await type_text("first")
    xdo("key", "shift+Return")
    await type_text("second")
    expected = "first\nsecond"
    if mode == "ctrl":
        xdo("key", "Return")
        await type_text("third")
        expected += "\nthird"
    await capture("multiline")
    assert not requested("send_message", group), "换行时提前发送消息"
    xdo("key", "ctrl+Return" if mode == "ctrl" else "Return")

    async def received():
        rows = (await writer.ok("get_messages", conversation=group))["messages"]
        return rows[-1]["text"] == expected and rows[-1]["from"] == 2

    await until(received, f"未收到预期的多行消息 {expected!r}")
    if mode == "enter":
        await type_text("shortcut")
        expected = "shortcut"
        xdo("key", "ctrl+Return")
        await until(received, "默认模式下 Ctrl+Enter 没有发送")
