from contextlib import contextmanager
import subprocess

from captions import upload
from desktop import until
from ui_capture import require_xvfb
from ui_sending import timeline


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


def screen(win):
    return subprocess.check_output(["import", "-window", win, "-depth", "8", "rgb:-"], timeout=6)


def painted(rgb):
    return sum(max(abs(a - b) for a, b in zip(pixel, (252, 68, 119))) <= 3
               for pixel in zip(rgb[::3], rgb[1::3], rgb[2::3]))


def changed_area(before, after):
    width = 700
    pixels = [i for i in range(0, len(before), 3)
              if max(abs(a - b) for a, b in zip(before[i:i + 3], after[i:i + 3])) > 24]
    columns = [i // 3 % width for i in pixels]
    rows = [i // 3 // width for i in pixels]
    return min(columns), min(rows), max(columns) + 1, max(rows) + 1


async def check_thumbnail(name, win, writer, group, click, xdo, capture, gate, requested):
    data = subprocess.check_output(["convert", "-size", "600x450", "xc:#fc4477", "png:-"], timeout=4)
    gate.hold.add("get_attachment")
    await upload(writer, group, 2001, data)
    await writer.ok("finish_attachment", upload=2001, caption="picture caption")
    await writer.ok("send_message", conversation=group, client_id=2002, text="after picture")
    await gate.caught("get_attachment")
    await capture("picture-loading")
    before = timeline(win)
    assert not painted(before), "图片下载之前已经出现图片"
    await gate.release("get_attachment")
    await until(lambda: painted(screen(win)) > 40000, "聊天中没有直接显示图片")
    await capture("picture-shown")
    left, top, right, bottom = changed_area(before, timeline(win))
    assert 236 <= right - left <= 242 and 176 <= bottom - top <= 182, (
        f"图片加载后其他内容发生移动，变化范围 {right - left}×{bottom - top}")
    start = len(gate.messages)
    middle = (350 + (left + right) // 2, 110 + (top + bottom) // 2)
    xdo("keydown", "ctrl")
    await click(middle)
    await capture("picture-selected")
    await click(middle)
    xdo("keyup", "ctrl")
    await capture("picture-deselected")
    assert not requested("get_attachment", start=start), "按住 Ctrl 选择图片消息时打开了大图"
    await click(middle)
    await until(lambda: requested("get_attachment", start=start), "点按图片后没有打开大图")
    await until(lambda: painted(screen(win)) > 60000, "没有显示大图")
    await capture("picture-opened")
    print(f"PASS {name} 聊天中直接显示图片、加载前后版面不变、多选时不打开、点按打开大图")


async def check_restored(name, win, writer, group, data, capture, requested):
    def saved():
        return list(data.glob("chat-rust/*/pictures/*/*.png"))

    assert len(saved()) == 1, saved()
    await until(lambda: painted(screen(win)) > 40000, "重启后没有显示图片")
    await capture("picture-restored")
    assert not requested("get_attachment"), "重启后重新下载了图片"
    messages = (await writer.ok("get_messages", conversation=group))["messages"]
    picture = next(m["id"] for m in messages if m.get("attachment"))
    await writer.ok("delete_message", conversation=group, message=picture)
    await until(lambda: not painted(screen(win)), "撤回后仍显示图片")
    await until(lambda: not saved(), "撤回后没有删除本机保存的图片")
    print(f"PASS {name} 重启后不下载即可显示图片、撤回后删除本机文件")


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
