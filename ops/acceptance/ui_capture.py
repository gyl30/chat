import asyncio
import os
from pathlib import Path
import re
import subprocess

from desktop import until


def require_xvfb():
    display = re.fullmatch(r":(\d+)(\.0)?", os.environ["DISPLAY"])
    if display is None:
        raise RuntimeError("截图验收仅能运行在本地独立 Xvfb")
    pid = int(Path(f"/tmp/.X{display[1]}-lock").read_text())
    if Path(f"/proc/{pid}/comm").read_text().strip() != "Xvfb":
        raise RuntimeError("截图验收需要 Xvfb")


def set_backdrop():
    require_xvfb()
    subprocess.run(["xsetroot", "-solid", "#ffe163"], check=True, timeout=4)


async def check_capture(win, xdo, click, capture, requested):
    set_backdrop()
    display = {
        key: int(value)
        for key, value in (line.split("=") for line in xdo("getwindowgeometry", "--shell", win).splitlines())
        if key in ("X", "Y")
    }
    bright, red = b"\xff\xe1\x63", b"\xf5\x22\x2d"
    inside, outside = (display["X"] - 20, 400), (20, 830)

    async def screen(*crop):
        await asyncio.sleep(.1)
        return subprocess.check_output(["import", "-window", "root", *crop, "-depth", "8", "rgb:-"], timeout=6)

    async def shaded(point):
        return await screen("-crop", "1x1+%d+%d" % point) != bright

    async def drag(start, end):
        points = [(display["X"] + x, display["Y"] + y) for x, y in (start, end)]
        xdo("mousemove", *points[0], "mousedown", 1)
        await asyncio.sleep(.1)
        xdo("mousemove", *points[1])
        await asyncio.sleep(.1)
        xdo("mouseup", 1)

    async def opened():
        return await shaded(inside)

    async def closed():
        return not await shaded(inside)

    async def selected():
        return not await shaded(inside) and await shaded(outside)

    async def drawn():
        return (await screen()).count(red) > 500

    async def erased():
        return (await screen()).count(red) < 500

    await click((977, 734))
    await until(opened, "截图窗口没有盖住屏幕")
    await drag((300, 200), (1079, 700))
    xdo("key", "Escape")
    await until(closed, "Esc 没有关闭截图窗口")

    await click((979, 735))
    await until(opened, "无法再次截图")
    await drag((-40, 20), (900, 690))
    await until(selected, "选区内没有显示原图")
    xdo("mousemove", display["X"] + 495, display["Y"] + 718, "click", 1)
    await drag((100, 100), (400, 300))
    await until(drawn, "没有画出矩形")
    xdo("key", "ctrl+z")
    await until(erased, "撤销没有去掉矩形")
    xdo("key", "Return")
    await until(closed, "完成后没有关闭截图窗口")
    await capture("strip")
    assert not any(requested(op) for op in ("begin_attachment", "finish_attachment", "send_message")), "编辑期间上传"
    print("PASS 截图窗口、选区、标注、撤销、完成和编辑期间未上传")
