import asyncio
import subprocess

from desktop import until


TEXT_Y = 307


async def choose_incoming(win, xdo, capture, point):
    xdo("mousemove", "--window", win, *point, "click", 3)
    await capture("menu")
    xdo("key", "Up", "Return")


async def drag_copy(win, xdo, capture, body, start, end, y):
    xdo("mousemove", "--window", win, start, y, "mousedown", 1)
    try:
        for step in range(1, 7):
            xdo("mousemove", "--window", win, start + (end - start) * step // 6, y)
            await asyncio.sleep(.06)
    finally:
        xdo("mouseup", 1)
    await capture(f"selection-{start}")
    xdo("key", "ctrl+c")
    await asyncio.sleep(.4)
    value = subprocess.run(["xclip", "-o", "-selection", "clipboard"],
                           capture_output=True, timeout=3).stdout.decode()
    assert len(value) >= 3 and value in body and value != body, f"未复制正文片段 {value!r}"
    return value


async def check_selection(win, writer, group, read, xdo, capture):
    body = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    await writer.ok("send_message", conversation=group, client_id=2450, text=body)
    await until(read, "选段测试消息没有显示为已读")
    await capture("selection-source")

    def header():
        return subprocess.check_output([
            "import", "-window", win, "-crop", "700x50+350+34", "-depth", "8", "rgb:-"
        ], timeout=6)

    idle = header()
    first = await drag_copy(win, xdo, capture, body, 460, 526, TEXT_Y)
    second = await drag_copy(win, xdo, capture, body, 540, 481, TEXT_Y)
    assert first != second, "反向拖选仍复制上一次内容"
    xdo("mousemove", "--window", win, 830, 432, "mousedown", 1)
    try:
        xdo("mousemove", "--window", win, 485, TEXT_Y)
    finally:
        xdo("mouseup", 1)
    xdo("click", 1)
    await capture("outside")
    assert header() == idle, "点按气泡误进入了选择状态"

    async def choose():
        await choose_incoming(win, xdo, capture, (485, TEXT_Y))
        await until(lambda: header() != idle, "右键菜单没有进入选择状态")

    async def leave():
        xdo("mousemove", "--window", win, 830, 600)
        await until(lambda: header() == idle, "没有退出选择状态")

    await choose()
    await capture("single")
    one = header()
    xdo("mousemove", "--window", win, 830, 226, "click", 1)
    await until(lambda: header() != one, "点按其他消息没有增加选择")
    await capture("two")
    xdo("mousemove", "--window", win, 1099, 59, "click", 1)
    await asyncio.sleep(.4)
    copied = subprocess.run(["xclip", "-o", "-selection", "clipboard"],
                            capture_output=True, timeout=3).stdout.decode()
    assert copied == f"新方案放在群文件里了。\n{body}", f"复制所选消息得到 {copied!r}"
    assert header() != idle, "复制后不应退出选择状态"
    xdo("key", "Escape")
    await leave()
    print("PASS 气泡内双向拖选复制，右键进入选择状态、多选复制和退出")
