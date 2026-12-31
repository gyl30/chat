import subprocess

from desktop import until

WIDTH = 760
TIMELINE = f"{WIDTH}x530+350+110"


def timeline(win):
    return subprocess.check_output(["import", "-window", win, "-crop", TIMELINE, "-depth", "8", "rgb:-"], timeout=5)


def difference(before, after):
    pairs = zip(zip(before[::3], before[1::3], before[2::3]), zip(after[::3], after[1::3], after[2::3]))
    return sum(max(abs(a - b) for a, b in zip(*pair)) > 24 for pair in pairs)


async def check_sending(win, writer, group, direct, controls, click, type_text, xdo, capture, gate, requested):
    await click(controls.composer)
    await type_text("instant")
    before = timeline(win)
    gate.hold_requests.add("send_message")
    xdo("key", "Return")
    await until(lambda: gate.held_requests, "没有发出消息")
    await until(lambda: difference(before, timeline(win)) > 300, "服务端确认之前没有显示待发送的消息")
    await capture("sending")
    await gate.release_requests("send_message")

    async def received():
        rows = (await writer.ok("get_messages", conversation=group))["messages"]
        return rows[-1]["text"] == "instant" and rows[-1]["from"] == 2

    await until(received, "对方没有收到消息")
    await capture("delivered")

    delivered = timeline(win)
    start = len(gate.messages)
    x, y = controls.group
    await click((x, y + 66))
    await until(lambda: requested("get_messages", direct, start), "未切到私聊")
    await capture("elsewhere")
    assert difference(delivered, timeline(win)) > 300, "切换后仍显示原会话"
    gate.hold.add("get_messages")
    start = len(gate.messages)
    await click(controls.group)
    await until(lambda: requested("get_messages", group, start), "未返回群聊")
    await until(lambda: difference(delivered, timeline(win)) < 300, "历史返回之前没有显示上次的内容")
    await capture("reopened")
    await gate.release("get_messages")
    await capture("refreshed")
    assert difference(delivered, timeline(win)) < 300, "历史返回后画面发生跳动"
    print("PASS 待发送消息立即显示、送达替换、切回会话先显示上次内容且不跳动")
