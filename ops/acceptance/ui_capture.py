import asyncio
import os
from pathlib import Path
import re
import subprocess

from desktop import until


CONTROLS = {
    "gtk": (None, 530, 380),
    "gpui": ((122, 99), 470, 368),
    "egui": ((35, 154), 458, 318),
    "cxx-qt": ((124, 200), 609, 425),
    "tauri": ((110, 220), 609, 446),
    "dioxus": ((110, 220), 609, 446),
    "slint": ((134, 183), 530, 348),
}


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


async def check_iced_canvas(win, xdo, click, capture):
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


async def check_capture(name, win, menu_y, xdo, click, capture, requested):
    set_backdrop()
    if name == "iced":
        await check_iced_canvas(win, xdo, click, capture)
    else:
        await check_tool_canvas(name, win, menu_y, xdo, click, capture)
    assert not any(requested(op) for op in ("begin_attachment", "finish_attachment", "send_message")), "预览期间上传"
    print(f"PASS {name} 截图、拖动预览、撤销与重做、编辑期间未上传")


async def check_tool_canvas(name, win, menu_y, xdo, click, capture):
    entry, files, screenshot = CONTROLS[name]
    await click((26, menu_y))
    if entry is None:
        xdo("key", "Tab", "Return")
    else:
        await click(entry)
    await asyncio.sleep(.6)
    await click((390, files))
    await capture("files")
    await click((390, screenshot))
    width = int(re.search(r"WIDTH=(\d+)", xdo("getwindowgeometry", "--shell", win))[1])

    def marker():
        rgb = subprocess.check_output(["import", "-window", win, "-depth", "8", "rgb:-"], timeout=6)
        yellow = b"\xff\xe1\x63"
        size = rgb.count(yellow)
        if size < 500:
            return None
        y, x = divmod(rgb.rindex(yellow) // 3, width)
        top = rgb.index(yellow) // 3 // width
        end = ((top + y) // 2 * width + x + 1) * 3
        band = 0
        while band < width and rgb[end - 3:end] == yellow:
            band += 1
            end -= 3
        return band, x, y

    await asyncio.sleep(3)
    preview_band, _, bottom = await until(marker, "截屏预览无测试色块")
    await capture("preview")
    await click((390, bottom + 34))

    def canvas():
        mark = marker()
        return mark if mark and abs(mark[2] - bottom) > 40 else None

    canvas_band, x, y = await until(canvas, "未打开图片编辑页")
    await capture("canvas")

    def guide():
        frame = subprocess.check_output([
            "import", "-window", win, "-crop", f"194x134+{x - 197}+{y - 139}",
            "-depth", "8", "rgb:-"
        ], timeout=6)
        return sum(r > 210 and g < 75 and b < 90 for r, g, b in zip(frame[::3], frame[1::3], frame[2::3]))

    before = guide()
    xdo("mousemove", "--window", win, x - 190, y - 132, "mousedown", 1)
    await asyncio.sleep(.15)
    try:
        for step in range(1, 6):
            xdo("mousemove", "--window", win, x - 190 + 36 * step, y - 132 + 24 * step)
            await asyncio.sleep(.08)
        await until(lambda: guide() > before + 300, "拖动期间未显示框选边界")
        await capture("drag")
    finally:
        xdo("mouseup", 1)

    def enlarged():
        mark = marker()
        return mark if mark and mark[0] > canvas_band * 1.5 else None

    _, _, bottom = await until(enlarged, "框选后原图右下角没有放大")
    await capture("crop")
    xdo("key", "--delay", "0", "ctrl+z")
    await until(lambda: marker() == (canvas_band, x, y), "撤销框选未还原画布")
    xdo("key", "--delay", "0", "ctrl+y")
    _, _, bottom = await until(enlarged, "重做框选未恢复裁剪")
    await capture("redo")
    await click((390, bottom + 34))

    def edited():
        mark = marker()
        return mark and mark[0] > preview_band * 1.5 and abs(mark[2] - bottom) > 40

    await until(edited, "完成编辑后未返回已裁剪的预览")
    await capture("edited")
