import asyncio
import subprocess

from desktop import until
from ui_selection import TEXT_Y, drag_copy


async def check_rich(name, win, writer, group, read, xdo, click, capture):
    url = "http://127.0.0.1:1/verify-message"
    link = f"[查看项目说明文档]({url})"
    if name == "slint":
        link = f"[查看项目]({url})[说明文档]({url}/second)"
    body = (f"{link} **粗体** *斜体* ~~删除~~\n\n"
            "![图片说明](http://127.0.0.1:1/image) <b>原样标签</b>\n\n"
            "```text\nexample code\n```")
    if name == "slint":
        body += f"\n\n**宽字 W** `{'i' * 24}` [目标选取位置]({url}/narrow)"
        body += f"\n\n`{'W' * 36} {'W' * 38}` [第二行目标]({url}/wide)"
    await writer.ok("send_message", conversation=group, client_id=2304, text=body, markdown=True)
    await capture("rich")
    await until(read, "富文本消息没有显示为已读")
    label = "查看项目说明文档"
    y = TEXT_Y[name]
    await drag_copy(win, xdo, capture, label, 428, 508, y)
    part = await drag_copy(win, xdo, capture, label + " 粗体 斜体 删除", 578, 468, y)
    assert "档" in part and "粗" in part, f"未跨样式选中正文 {part!r}"
    if name == "slint":
        from ui_slint_rich import check_mixed_width
        await check_mixed_width(win, xdo, capture, body)
    await click((602, y))
    await asyncio.sleep(.5)
    subprocess.run(
        ["xdotool", "mousemove", "--window", win, "464" if name == "slint" else "460", str(y), "mousedown", "1",
         "sleep", "0.22", "mouseup", "1"], check=True, timeout=5,
    )
    await capture("rich-link")
    positions = {
        "gtk": (390, 149), "cxx-qt": (390, 177), "slint": (390, 142),
        "egui": (390, 128), "iced": (495, 425), "gpui": (390, 178),
        "tauri": (390, 184), "dioxus": (390, 184),
    }
    await click(positions[name])

    def copied():
        result = subprocess.run(
            ["xclip", "-o", "-selection", "clipboard"], capture_output=True, timeout=3,
        )
        return result.stdout == url.encode()

    await until(copied, "链接确认页未复制正确地址")
    print(f"PASS {name} Markdown 链接内选段、跨样式拖选、链接确认和复制地址")
