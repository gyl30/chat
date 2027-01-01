import asyncio

from websockets.asyncio.server import serve

from desktop import until
from ui_sending import WIDTH, difference, settled, timeline

COUNT = 70
PILL = 29 * WIDTH * 3
MAX_RETRY_SECONDS = 15


async def scroll(win, xdo, button):
    xdo("mousemove", "--window", win, 680, 400)
    for _ in range(6):
        xdo("click", "--repeat", 40, "--delay", 8, button)
        await asyncio.sleep(0.3)
    xdo("mousemove", "--window", win, 680, 745)
    return await settled(win)


async def fill(win, writer, group, controls, click, xdo, capture):
    for i in range(COUNT):
        await writer.ok("send_message", conversation=group, client_id=3000 + i, text=f"offline history {i} " + "=" * (i % 40))
    x, y = controls.group
    for point in ((x, y + 66), (x, y)):
        await asyncio.sleep(1)
        await click(point)
    await asyncio.sleep(1)
    top = await scroll(win, xdo, 4)
    await capture("online-top")
    end = await scroll(win, xdo, 5)
    await capture("online-end")
    return top, end


async def check_offline(win, writer, group, controls, click, type_text, xdo, capture, gate, port, shown):
    def calls(method):
        return [r["params"] for r in gate.messages if r["method"] == method]

    top, end = shown
    await asyncio.sleep(1)
    await capture("offline-list")
    empty = timeline(win)
    await click(controls.group)
    await until(lambda: difference(empty, timeline(win)) > 300, "离线时没有显示本机保存的消息")
    await settled(win)
    await capture("offline-end")
    half = len(end) // 6 * 3
    assert difference(end[half:], timeline(win)[half:]) < 3000, "离线时显示的不是最近的消息"
    first = await scroll(win, xdo, 4)
    await capture("offline-top")
    assert difference(top[:-PILL], first[PILL:]) < 3000, "离线时不能翻到本机保存的最早消息"
    await scroll(win, xdo, 5)
    await writer.ok("send_message", conversation=group, client_id=4000, text="sent while away")
    before = timeline(win)
    connected = asyncio.Event()

    async def reconnect(socket):
        connected.set()
        await gate.handle(socket)

    async with serve(reconnect, "127.0.0.1", port):
        await asyncio.wait_for(connected.wait(), MAX_RETRY_SECONDS + 5)
        await until(lambda: calls("sync"), "重连后没有同步会话")
        assert calls("sync")[0]["since"] > 0, "重新读取了整个会话列表"
        await until(lambda: difference(before, timeline(win)) > 300, "没有显示离线期间的消息")
        pages = await until(lambda: [p for p in calls("get_messages") if p["conversation"] == group],
                            "重连后没有请求增量消息")
        assert all(p.get("since", 0) > 0 for p in pages), pages
        await capture("reconnected")
        await click(controls.composer)
        await type_text("back online")
        xdo("key", "Return")

        async def received():
            rows = (await writer.ok("get_messages", conversation=group))["messages"]
            return rows[-1]["text"] == "back online" and rows[-1]["from"] == 2

        await until(received, "重新连接后没有发出消息")
        await capture("sent")
    print("PASS 离线启动后显示会话和消息、翻阅本机历史、重连只取变化、继续收发")
