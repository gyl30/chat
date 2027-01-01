import subprocess

from desktop import until


async def check_menus(win, writer, group, click, type_text, xdo, capture, gate):
    async def messages():
        return (await writer.ok("get_messages", conversation=group))["messages"]

    async def choose(point, stage, *keys):
        xdo("mousemove", "--window", win, *point, "click", 3)
        await capture(stage)
        xdo("key", "--delay", 120, *keys, "Return")

    def clipboard():
        value = subprocess.run(["xclip", "-o", "-selection", "clipboard"], capture_output=True, timeout=3)
        return value.stdout.decode()

    def requests(method):
        return [m["params"] for m in gate.messages if m["method"] == method]

    first = (await messages())[0]
    incoming = (450, 188)
    await choose(incoming, "copy-menu", "Down", "Down", "Down")
    await until(lambda: clipboard() == first["text"], "右键复制的正文与原消息不一致")
    await choose(incoming, "reply-menu", "Down")
    await capture("reply-composer")
    await type_text("menu-reply")
    xdo("key", "Return")

    async def reply():
        last = (await messages())[-1]
        return last if last["text"] == "menu-reply" else None

    sent = await until(reply, "另一名成员未收到右键回复")
    assert sent["reply"]["id"] == first["id"], sent
    await capture("sent")

    outgoing = (976, 359)

    async def open_edit(stage):
        await choose(outgoing, f"{stage}-menu", "Down", "Down", "Down")
        await capture(f"{stage}-dialog")
        await click((555, 336))
        xdo("key", "--delay", 150, "ctrl+a")

    await open_edit("discard")
    await type_text("do-not-save")
    xdo("key", "--delay", 150, "ctrl+a", "ctrl+c")
    await until(lambda: clipboard() == "do-not-save", "编辑框未显示修改后的正文")
    await click((739, 535))
    await capture("discarded")
    assert not requests("edit_message"), "关闭编辑时发出了保存请求"
    assert (await messages())[-1]["text"] == sent["text"]
    await open_edit("edit")
    xdo("key", "ctrl+c")
    await until(lambda: clipboard() == sent["text"], "重新编辑时未恢复原文")
    await type_text("menu-edited")
    await click((662, 535))

    async def edited():
        last = (await messages())[-1]
        return last["id"] == sent["id"] and last["text"] == "menu-edited" and last["reply"]["id"] == first["id"]

    await capture("edited")
    await until(edited, "另一名成员未看到原回复更新")
    assert len(requests("edit_message")) == 1

    async def retract(stage):
        await choose(outgoing, f"{stage}-menu", "Up")
        await capture(f"{stage}-dialog")

    await retract("cancel")
    await click((720, 435))
    await capture("cancelled")
    assert not requests("delete_message"), "取消撤回时发出了撤回请求"
    assert await edited(), "取消撤回后原回复发生变化"
    await retract("confirm")
    await click((630, 435))

    async def deleted():
        last = (await messages())[-1]
        return last["id"] == sent["id"] and last["deleted"]

    await until(deleted, "另一名成员未看到撤回提示")
    deletions = requests("delete_message")
    assert deletions == [dict(conversation=group, message=sent["id"])], deletions
    await capture("retracted")
    print("PASS 群聊右键复制、引用回复、编辑及撤回，取消不提交，确认只提交一次")
