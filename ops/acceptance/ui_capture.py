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

    async def yellow_pixels():
        await asyncio.sleep(.15)
        rgb = subprocess.check_output(["import", "-window", win, "-depth", "8", "rgb:-"], timeout=6)
        return rgb.count(b"\xff\xe1\x63")

    async def canvas():
        count = await yellow_pixels()
        return count if count > 500 else None

    await click((878, 713))
    full = await until(canvas, "未进入截图画布")
    await capture("canvas")

    async def anchored():
        return await yellow_pixels() == 0

    async def selected():
        count = await yellow_pixels()
        return count if 0 < count < full // 2 else None

    xdo("mousemove", "--window", win, 540, 360, "mousedown", 1)
    try:
        await until(anchored, "按下时没有定位框选起点")
        xdo("mousemove", "--window", win, 975, 625)
        area = await until(selected, "拖动期间未遮罩选区外的图像")
        await capture("drag")
    finally:
        xdo("mouseup", 1)

    async def restored():
        return await yellow_pixels() == full

    async def reapplied():
        return await yellow_pixels() == area

    xdo("key", "--delay", "0", "ctrl+z")
    await until(restored, "撤销框选未还原画布")
    await capture("undo")
    xdo("key", "--delay", "0", "ctrl+y")
    await until(reapplied, "重做框选未恢复选区")
    await capture("redo")
    assert not any(requested(op) for op in ("begin_attachment", "finish_attachment", "send_message")), "预览期间上传"
    print("PASS 截图、拖动预览、撤销与重做、编辑期间未上传")
