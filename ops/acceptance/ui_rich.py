import asyncio
import subprocess

from desktop import until
from ui_selection import TEXT_Y, drag_copy


async def check_rich(win, writer, group, read, xdo, click, capture):
    url = "http://127.0.0.1:1/verify-message"
    link = f"[查看项目说明文档]({url})"
    body = (f"{link} **粗体** *斜体* ~~删除~~\n\n"
            "![图片说明](http://127.0.0.1:1/image) <b>原样标签</b>\n\n"
            "```text\nexample code\n```")
    await writer.ok("send_message", conversation=group, client_id=2304, text=body, markdown=True)
    await capture("rich")
    await until(read, "富文本消息没有显示为已读")
    label = "查看项目说明文档"
    await drag_copy(win, xdo, capture, label, 428, 508, TEXT_Y)
    part = await drag_copy(win, xdo, capture, label + " 粗体 斜体 删除", 578, 468, TEXT_Y)
    assert "档" in part and "粗" in part, f"未跨样式选中正文 {part!r}"
    await click((602, TEXT_Y))
    await asyncio.sleep(.5)
    subprocess.run(
        ["xdotool", "mousemove", "--window", win, "460", str(TEXT_Y), "mousedown", "1",
         "sleep", "0.22", "mouseup", "1"], check=True, timeout=5,
    )
    await capture("rich-link")
    await click((495, 425))

    def copied():
        result = subprocess.run(
            ["xclip", "-o", "-selection", "clipboard"], capture_output=True, timeout=3,
        )
        return result.stdout == url.encode()

    await until(copied, "链接确认页未复制正确地址")
    print("PASS Markdown 链接内选段、跨样式拖选、链接确认和复制地址")
