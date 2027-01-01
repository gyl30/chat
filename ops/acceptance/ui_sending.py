import asyncio
import subprocess

from websockets.asyncio.server import serve

from desktop import Gate, until

WIDTH = 760
TIMELINE = f"{WIDTH}x530+350+110"


def timeline(win):
    return subprocess.check_output(["import", "-window", win, "-crop", TIMELINE, "-depth", "8", "rgb:-"], timeout=5)


def difference(before, after):
    pairs = zip(zip(before[::3], before[1::3], before[2::3]), zip(after[::3], after[1::3], after[2::3]))
    return sum(max(abs(a - b) for a, b in zip(*pair)) > 24 for pair in pairs)


async def settled(win):
    before = timeline(win)

    async def stable():
        nonlocal before
        await asyncio.sleep(0.4)
        after = timeline(win)
        changed = difference(before, after)
        before = after
        return after if changed < 50 else None

    return await until(stable, "消息区没有稳定下来")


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
    await check_recycled_rows(win, writer, group, controls, click, capture, gate)


async def check_recycled_rows(win, writer, group, controls, click, capture, gate):
    async def send_rows(first, count, text):
        for index in range(first, first + count):
            row = await writer.ok("send_message", conversation=group, client_id=index, text=text)
        await until(lambda: any(r["method"] == "mark_read" and r["params"].get("message") == row["id"]
                                for r in gate.messages), "连续消息未读到末尾")
        return await settled(win)

    before = await send_rows(60000, 210, "甲" * 14)
    after = await send_rows(60300, 20, "十" * 14)
    await capture("recycled")
    x, y = controls.group
    await click((x, y + 66))
    await until(lambda: difference(after, timeline(win)) > 300, "未离开连续消息所在会话")
    await click(controls.group)
    refreshed = await settled(win)
    await capture("recycled-reopened")
    assert difference(before, refreshed) > 3000, "等宽消息样本未覆盖可见区域"
    assert difference(after, refreshed) < 300, "连续接收等宽消息后有旧文字残留"
    print("PASS 消息窗口滚动替换等宽文字，切换会话前后正文一致")


async def check_replay(gate, proxy, group, restart, login, xdo):
    expected = ["first", "same", "same", "last"]

    async def send(text):
        xdo("type", "--delay", 55, text)
        xdo("key", "Return")
        await asyncio.sleep(0.2)

    gate.hold.update(("send_message", "message"))
    await send(expected[0])
    await gate.caught("send_message")
    (committed,) = [reply["result"]["id"] for method, reply in gate.held if method == "send_message"]
    gate.hold_requests.add("send_message")
    await send(expected[1])
    port = proxy.sockets[0].getsockname()[1]
    proxy.close()
    await proxy.wait_closed()
    for text in expected[2:]:
        await send(text)
    await restart()
    peer = await login("a", "a")

    async def delivered():
        rows = (await peer.ok("get_messages", conversation=group))["messages"]
        sent = [row for row in rows if row["id"] >= committed and row["from"] == 2]
        return sent if any(row["text"] == expected[-1] for row in sent) else None

    async with serve(Gate(gate.upstream).handle, "127.0.0.1", port):
        rows = await until(delivered, "重启后排队中的消息没有发完")
        assert rows[0]["id"] == committed and [row["text"] for row in rows] == expected, rows
    print("PASS 丢失回执后重启服务，首条消息未重复，后续同文消息按发送次数和顺序送达")
