import asyncio
import subprocess

from desktop import until


TEXT_Y = {
    "cxx-qt": 307, "dioxus": 352, "egui": 326, "gpui": 327,
    "gtk": 353, "iced": 307, "slint": 322, "tauri": 352,
}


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


async def check_selection(name, win, writer, group, read, xdo, capture):
    body = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    await writer.ok("send_message", conversation=group, client_id=2450, text=body)
    await until(read, "选段测试消息没有显示为已读")
    await capture("selection-source")

    def action_bar():
        return subprocess.check_output([
            "import", "-window", win, "-crop", "670x32+360+652", "-depth", "8", "rgb:-"
        ], timeout=6)

    if name == "iced":
        idle = action_bar()
    first = await drag_copy(win, xdo, capture, body, 460, 526, TEXT_Y[name])
    second = await drag_copy(win, xdo, capture, body, 540, 481, TEXT_Y[name])
    assert first != second, "反向拖选仍复制上一次内容"
    if name == "iced":
        xdo("mousemove", "--window", win, 830, 432, "mousedown", 1)
        try:
            xdo("mousemove", "--window", win, 485, 307)
        finally:
            xdo("mouseup", 1)
        await capture("outside")
        assert action_bar() == idle, "从气泡外按下后松开误选了消息"
        xdo("click", 1)
        await until(lambda: action_bar() != idle, "单击消息没有显示操作栏")
        await capture("single")
    print(f"PASS {name} 气泡内双向拖选复制")
