from collections import Counter
import json
from pathlib import Path
import subprocess

from desktop import until


def outgoing_pixels(win, region="350x530+770+96"):
    return subprocess.check_output(
        ["import", "-window", win, "-crop", region, "-depth", "8", "rgb:-"],
        timeout=5,
    )


async def check_receipts(win, author, peer, rooms, switch, capture):
    group, direct, channel = rooms
    source = Path(__file__).resolve().parents[2] / "qt/themes/daylight.json"
    read = bytes.fromhex(json.loads(source.read_text())["colors"]["read"][1:])

    def read_pixels():
        pixels = outgoing_pixels(win)
        counts = Counter(zip(pixels[::3], pixels[1::3], pixels[2::3]))
        return sum(count for rgb, count in counts.items()
                   if max(abs(x - y) for x, y in zip(rgb, read)) <= 12)

    def has_read():
        return read_pixels() >= 2

    async def send(room, client_id, body):
        sent = await author.ok("send_message", conversation=room, client_id=client_id, text=body)
        return sent["id"]

    mid = await send(group, 3101, "今天下午三点见。")
    await capture("group-sent")
    assert not has_read(), "自己的已读位置不应触发双勾"
    await peer.ok("mark_read", conversation=group, message=mid)
    await until(has_read, "其他群成员阅读后未显示双勾")
    await capture("group-read")
    previous = outgoing_pixels(win)
    await author.ok("edit_message", conversation=group, message=mid, text="改到下午四点见。")
    await until(lambda: outgoing_pixels(win) != previous, "编辑后气泡没有更新")
    await capture("group-edited")
    assert has_read(), "编辑后丢失已读状态"

    await peer.ok("leave_group", conversation=group)
    await until(lambda: not has_read(), "已离群成员仍计入已读")
    await author.ok("invite_group_members", conversation=group, members=[1])
    history = await peer.ok("get_messages", conversation=group)
    assert not history["messages"], "重新入群后看到了旧消息"
    await capture("group-rejoined")
    assert not has_read(), "重新入群的成员不应计入入群前的消息"
    newer = await send(group, 3102, "收到请回复。")
    await peer.ok("mark_read", conversation=group, message=newer)
    await until(has_read, "重新入群后未显示新消息的回执")
    await capture("group-new")
    await author.ok("delete_message", conversation=group, message=newer)
    await until(lambda: not has_read(), "撤回消息仍显示回执")
    await capture("group-revoked")

    await switch(1, direct)
    mid = await send(direct, 3103, "明天再联系。")
    await capture("direct-sent")
    assert not has_read(), "群聊回执串入私聊"
    await peer.ok("mark_read", conversation=direct, message=mid)
    await until(has_read, "私聊阅读后未显示双勾")
    await capture("direct-read")
    await switch(2, channel)
    post = await send(channel, 3104, "本周更新")
    await peer.ok("mark_read", conversation=channel, message=post)
    await capture("channel")
    assert not has_read(), "频道泄露了订阅者的阅读状态"
    await switch(1, direct)
    await until(has_read, "重开私聊后未从历史恢复已读状态")
    await capture("direct-restored")

    for i in range(24):
        latest = await send(direct, 3200 + i, f"第 {i:02d} 条进度记录，等待对方阅读。")
    await until(lambda: not has_read(), "连续发送后未显示最新消息")
    await capture("latest")

    def visible_text():
        return outgoing_pixels(win, "240x400+800+170")

    bottom = visible_text()
    subprocess.run(["xdotool", "mousemove", "--window", win, "560", "420", "click",
                    "--repeat", "4", "--delay", "60", "4"], check=True, timeout=5)
    await capture("scroll-sent")
    before = visible_text()
    assert before != bottom, "没有滚动到较早的消息"
    prior = read_pixels()
    await peer.ok("mark_read", conversation=direct, message=latest)
    await until(lambda: read_pixels() > prior + 1, "翻阅历史时没有更新已读回执")
    await capture("scroll-read")
    assert visible_text() == before, "回执更新时改变了正在阅读的消息位置"
