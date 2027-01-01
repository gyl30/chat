import subprocess

from desktop import until
from ui_sending import settled


def blue_pixels(win, x, y):
    pixels = subprocess.check_output([
        "import", "-window", win, "-crop", f"24x24+{x - 12}+{y - 12}", "-depth", "8", "rgb:-"
    ], timeout=5)
    return sum(b - r > 80 for r, b in zip(pixels[::3], pixels[2::3]))


def add_option_visible(win, y):
    return blue_pixels(win, 414, y) > 200


async def check_poll(reader, writer, group, win, click, type_text, xdo, capture, gate):
    await click((364, 734))
    xdo("key", "--delay", 140, "Down", "Down", "Return")
    await until(lambda: add_option_visible(win, 298), "没有打开投票表单")
    await settled(win)
    await capture("poll-open")
    await type_text("When?")
    await click((500, 298))
    await type_text("9,30|10")
    await until(lambda: add_option_visible(win, 345), "未生成第二项输入框")
    await click((500, 345))
    await type_text("11,00")
    await until(lambda: add_option_visible(win, 392), "第二项输入没有生效")
    await settled(win)
    xdo("mousemove", "--window", win, 419, 298, "mousedown", 1, "sleep", 0.45,
        "mousemove", "--window", win, 419, 330, "sleep", 0.45,
        "mousemove", "--window", win, 419, 362, "sleep", 0.45, "mouseup", 1)
    await settled(win)
    await click((756, 597))
    await until(lambda: blue_pixels(win, 742, 598) > 100, "多选开关没有开启")
    await capture("poll-form")
    await click((764, 669))

    async def posted():
        rows = (await writer.ok("get_messages", conversation=group))["messages"]
        return next((m for m in rows if m.get("content") == "poll"), None)

    poll = await until(posted, "另一名成员未收到投票")
    assert poll["poll"]["multiple"]
    assert [o["label"] for o in poll["poll"]["options"]] == ["11,00", "9,30|10"]
    await capture("poll-posted")

    def votes():
        return [m["params"]["choices"] for m in gate.messages if m.get("method") == "vote_poll"]

    async def selection():
        rows = (await reader.ok("get_messages", conversation=group))["messages"]
        return next(m["poll"]["selection"] for m in rows if m["id"] == poll["id"])

    await click((870, 374))
    await click((870, 415))
    await capture("poll-choices")
    assert not votes() and await selection() == 0, "多选尚未确认就提交了投票"
    await click((925, 461))
    await until(selection, "其他设备未收到多选结果")
    await capture("poll-voted")
    assert votes() == [3] and await selection() == 3
    xdo("mousemove", "--window", win, 1040, 318, "click", 3)
    await capture("poll-menu")
    xdo("key", "--delay", 110, "Down", "Down", "Down", "Down", "Down", "Return")

    async def retracted():
        return await selection() == 0

    await until(retracted, "未撤回多选投票")
    assert votes() == [3, 0]
    print("PASS 拖动排序、保留选项标点、多选一次提交、跨设备读回和撤回")
