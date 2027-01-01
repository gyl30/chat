import subprocess

from desktop import until


def reply_position(win, top):
    left, width, height = 400, 180, 40
    crop = f"{width}x{height}+{left}+{top}"
    pixels = subprocess.check_output(["import", "-window", win, "-crop", crop, "-depth", "8", "rgb:-"], timeout=5)
    blue = [i for i, (r, b) in enumerate(zip(pixels[::3], pixels[2::3])) if b - r > 80]
    if not blue:
        return None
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

    async def open_topic(stage, top):
        start = len(gate.messages)
        xdo("mousemove", "--window", win, 1050, 318, "click", 3)
        await capture(f"{stage}-menu")
        await click((1100, 384))

        def requested():
            return any(m["method"] == "get_messages" and m["params"].get("thread") == root["id"]
                       and m["params"]["conversation"] == group for m in gate.messages[start:])

        await until(requested, "右键菜单未打开对应的群话题")
        position = await until(lambda: reply_position(win, top), "话题回复链接没有显示")
        await capture(stage)
        return position

    await open_topic("topic-first", 173)
    xdo("key", "Escape")
    await capture("topic-back")
    peer = await writer.ok("send_message", conversation=group, text="Noted", client_id=2045, reply_to=root["id"])

    async def send_reply(point, stage, text, target, count):
        await click(point)
        await capture(stage)
        await click(controls.composer)
        xdo("key", "Return")

        async def replied():
            rows = await sent()
            return rows if len(rows) >= count else None

        rows = await until(replied, "其他成员未收到话题回复")
        assert len(rows) == count, rows
        reply = rows[-1]
        assert reply["text"] == text and reply.get("reply") and reply["reply"]["id"] == target, reply
        await capture(f"{stage}-sent")

    position = await open_topic("topic-reopen", 235)
    await send_reply(position, "topic-reply", "draft", peer["id"], 2)
    await click(controls.composer)
    await type_text("followup")
    await open_topic("topic-original", 235)
    await send_reply((792, 635), "topic-root", "followup", root["id"], 3)
    print("PASS 群话题发布、右键查看、返回、保留草稿、逐条回复和回复原消息")
