import subprocess

from desktop import until


def peer_reply_position(win):
    left, top, width, height = 400, 235, 180, 40
    crop = f"{width}x{height}+{left}+{top}"
    pixels = subprocess.check_output(["import", "-window", win, "-crop", crop, "-depth", "8", "rgb:-"], timeout=5)
    blue = [i for i, (r, b) in enumerate(zip(pixels[::3], pixels[2::3])) if b - r > 80]
    if not blue:
        return 794, 260
    x = left + sum(i % width for i in blue) // len(blue)
    y = top + sum(i // width for i in blue) // len(blue)
    return x, y


async def check_topics(writer, group, win, controls, click, type_text, xdo, capture, gate):
    await click(controls.composer)
    await type_text("draft")
    await click((364, 734))
    await capture("topic-attachment")
    xdo("key", "Up", "Return")
    await capture("topic-new")
    await type_text("Review")
    await capture("topic-form")
    xdo("key", "Return")

    async def sent():
        rows = (await writer.ok("get_messages", conversation=group))["messages"]
        return [row for row in rows if row["from"] == 2]

    (root,) = await until(sent, "其他群成员未收到话题")
    assert root["text"] == "# Review" and not root.get("reply"), root
    await capture("topic-posted")

    async def open_topic(stage):
        start = len(gate.messages)
        xdo("mousemove", "--window", win, 1050, 318, "click", 3)
        await capture(f"{stage}-menu")
        await click((1100, 384))

        def requested():
            return any(m["method"] == "get_messages" and m["params"].get("thread") == root["id"]
                       and m["params"]["conversation"] == group for m in gate.messages[start:])

        await until(requested, "右键菜单未打开对应的群话题")
        await capture(stage)

    await open_topic("topic-first")
    xdo("key", "Escape")
    await capture("topic-back")
    peer = await writer.ok("send_message", conversation=group, text="Noted", client_id=2045, reply_to=root["id"])
    await open_topic("topic-reopen")
    await click(peer_reply_position(win))
    await capture("topic-reply")
    await click(controls.composer)
    xdo("key", "Return")

    async def replied():
        rows = await sent()
        return rows if len(rows) > 1 else None

    _, reply = await until(replied, "其他成员未收到话题回复")
    assert reply["text"] == "draft" and reply.get("reply") and reply["reply"]["id"] == peer["id"], reply
    await capture("topic-sent")
    print("PASS 群话题发布、右键查看、返回、保留草稿和回复另一名成员")
