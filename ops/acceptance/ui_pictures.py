from contextlib import contextmanager
import subprocess

from desktop import until
from ui_capture import require_xvfb


@contextmanager
def clipboard_content(text=None):
    require_xvfb()
    if text is None:
        kind = "image/png"
        data = subprocess.check_output(["convert", "-size", "96x64", "xc:#fc4477", "png:-"], timeout=4)
    else:
        kind, data = "UTF8_STRING", text.encode()
    with subprocess.Popen(["xclip", "-selection", "clipboard", "-t", kind, "-i", "-quiet"],
                          stdin=subprocess.PIPE, stderr=subprocess.DEVNULL) as clip:
        try:
            clip.stdin.write(data)
            clip.stdin.close()
            yield
        finally:
            clip.terminate()


async def check_pictures(win, writer, group, composer, click, type_text, xdo, capture, gate, requested):
    caption = "  picture caption  "
    await click(composer)
    await type_text(caption)

    def pixels():
        rgb = subprocess.check_output(["import", "-window", win, "-depth", "8", "rgb:-"], timeout=6)
        return rgb.count(b"\xfc\x44\x77")

    with clipboard_content():
        xdo("key", "ctrl+v")
        await until(lambda: pixels() > 500, "没有看到粘贴的图片")
    await capture("picture-draft")
    assert not requested("begin_attachment") and not requested("send_message")
    gate.hold.add("resume_session")
    await gate.down.close()
    await gate.caught("resume_session")
    xdo("key", "Return")
    await capture("offline-confirm")
    assert pixels() > 500 and not requested("begin_attachment") and not requested("send_message")
    start = len(gate.messages)
    await gate.release("resume_session")
    await until(lambda: requested("get_conversations", start=start), "没有重新连接")
    await capture("online")
    assert pixels() > 500 and not requested("begin_attachment") and not requested("send_message")
    gate.hold.add("begin_attachment")
    xdo("key", "Return")
    await gate.caught("begin_attachment")
    xdo("key", "Return")
    await capture("picture-waiting")
    assert not requested("send_message"), "等待上传期间重复回车发送了说明"
    await gate.release("begin_attachment")

    async def received():
        messages = (await writer.ok("get_messages", conversation=group))["messages"]
        return [m for m in messages if m.get("attachment")]

    images = await until(received, "另一账号未收到图片")
    assert len(images) == 1 and images[0].get("caption") == caption, images
    assert not requested("send_message"), "图片说明被作为独立正文发送"
    await capture("picture-sent")
    with clipboard_content("after image"):
        xdo("key", "--delay", 0, "ctrl+v", "Return")
        await capture("picture-next")

    async def next_message():
        messages = (await writer.ok("get_messages", conversation=group))["messages"]
        return any(m.get("text") == "after image" for m in messages)

    await until(next_message, "发送图片后仍有残留的正文")
    await click((964, 713))
    await click(composer)
    await type_text("**separate**")
    with clipboard_content():
        xdo("key", "ctrl+v")
        await until(lambda: pixels() > 500, "第二张图片没有预览")
    await capture("picture-markdown")
    xdo("key", "Return")

    async def separate():
        messages = (await writer.ok("get_messages", conversation=group))["messages"]
        images = [m for m in messages if m.get("attachment")]
        text = [m for m in messages if m.get("text") == "**separate**"]
        if len(images) < 2 or not text:
            return False
        assert len(images) == 2 and len(text) == 1 and text[0].get("markdown"), messages
        assert sum(bool(m.get("caption")) for m in images) == 1
        return True

    try:
        await until(separate, "Markdown 未和图片分开发送")
    except AssertionError:
        await capture("picture-failure")
        raise
    print("PASS iced 连续粘贴文字和回车、断线保留图片、重连、保留说明首尾空白、等待回执时重复回车、发送后清理原草稿、Markdown 分开发送")
