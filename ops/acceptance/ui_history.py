import asyncio
from contextlib import closing
import json
import os
from pathlib import Path
import signal
import statistics
import threading
import time

from desktop import until
from fixture import database
from ui_sending import WIDTH, difference, settled

ROWS = 3000


async def seed(db, group, writer, reader):
    start = int(time.time() * 1000) - ROWS * 1000
    with closing(database(db)) as conn, conn:
        conn.executemany(
            "INSERT INTO messages(conversation_id,sender_id,body,created_at) VALUES(?,?,?,?)",
            ((group, 1 + i % 2, f"第 {i} 条记录 " + f"历史消息 {i // 10} " * (i % 9 + 1), start + i * 1000)
             for i in range(ROWS)),
        )
    newest = await writer.ok("send_message", conversation=group, client_id=5010, text="最新记录")
    await reader.ok("mark_read", conversation=group, message=newest["id"])


def cpu_seconds(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def resident_kib(pid):
    lines = Path(f"/proc/{pid}/status").read_text().splitlines()
    return next(int(line.split()[1]) for line in lines if line.startswith("VmRSS:"))


def sample_motion(win, stop):
    from Xlib import X, display
    from ui_capture import require_xvfb

    require_xvfb()
    changes = []
    samples = 0
    previous = None
    with closing(display.Display()) as connection:
        window = connection.create_resource_object("window", int(win))
        while not stop.is_set():
            strip = window.get_image(575, 115, 11, 513, X.ZPixmap, 0xffffffff).data
            if previous is not None and strip != previous:
                changes.append(time.monotonic())
            previous = strip
            samples += 1
            stop.wait(0.003)
    assert len(changes) > 1, "未测到连续滚动"
    gaps = [(b - a) * 1000 for a, b in zip(changes, changes[1:])]
    return dict(samples=samples, changes=len(changes), median_gap_ms=round(statistics.median(gaps), 1))


async def check_history(win, proc, group, writer, unread, gate, xdo, capture, startup, rounds, motion=False):
    async def read():
        return await unread() == 0

    def pages():
        return [m["params"]["before"] for m in gate.messages if m["method"] == "get_messages"
                and m["params"]["conversation"] == group and m["params"].get("before")]

    async def scroll(button, batches):
        xdo("mousemove", "--window", win, 630, 410)
        for _ in range(batches):
            await asyncio.to_thread(xdo, "click", "--repeat", 128, "--delay", 16, button)
        xdo("mousemove", "--window", win, 600, 741)
        return await settled(win)

    for index in range(rounds):
        start = len(pages())
        end = await settled(win)
        rss = resident_kib(proc.pid)
        cpu = cpu_seconds(proc.pid)
        started = time.monotonic()
        metrics = {}
        if motion:
            stop = threading.Event()
            sampler = asyncio.create_task(asyncio.to_thread(sample_motion, win, stop))
            try:
                older = await scroll(4, 1)
            finally:
                stop.set()
                metrics = await sampler
        else:
            older = await scroll(4, 1)
        elapsed = time.monotonic() - started
        cost = cpu_seconds(proc.pid) - cpu
        if index == 0:
            await until(pages, "上翻没有加载历史分页")
        cursors = pages()[start:]
        assert all(a > b for a, b in zip(cursors, cursors[1:])), cursors
        await capture(f"history-{index}-older")
        changed = difference(older, end)
        assert changed > 3000, f"上翻没有改变可见消息，差异像素 {changed}，分页游标 {cursors}"
        await writer.ok("send_message", conversation=group, client_id=5011 + index, text="翻页期间的新消息")
        await asyncio.sleep(0.8)
        after = await settled(win)
        await capture(f"history-{index}-arrival")
        assert await unread() == 1, "阅读历史时提前已读"
        center = slice(60 * WIDTH * 3, -80 * WIDTH * 3)
        assert difference(older[center], after[center]) < 300, "新消息打断了历史阅读位置"
        if index == 0:
            await scroll(5, 2)
            await until(read, "反向滚动两倍距离仍未返回底部，检查分页时的滚动位置")
        else:
            xdo("mousemove", "--window", win, 1143, 676, "click", 1)
            await until(read, "点击未读按钮后没有恢复已读")
        await capture(f"history-{index}-bottom")
        print(json.dumps(dict(rows=ROWS, round=index + 1, mapped_ms=round(startup * 1000), rss_kib=rss,
                              scroll_ms=round(elapsed * 1000), scroll_cpu_ms=round(cost * 1000),
                              pages=len(cursors), final_rss_kib=resident_kib(proc.pid), **metrics)), flush=True)
    print("PASS 历史分页游标递减、来信时保持阅读位置、返回底部恢复已读")


async def check_idle(win, proc, group, writer, unread, capture):
    async def read():
        return await unread() == 0

    before = await settled(win)
    await asyncio.sleep(2)
    rss = resident_kib(proc.pid)
    cpu = cpu_seconds(proc.pid)
    started = time.monotonic()
    await asyncio.sleep(60)
    elapsed = time.monotonic() - started
    cost = cpu_seconds(proc.pid) - cpu
    print(json.dumps(dict(idle_ms=round(elapsed * 1000), idle_cpu_ms=round(cost * 1000),
                          rss_kib=rss, final_rss_kib=resident_kib(proc.pid))), flush=True)

    proc.send_signal(signal.SIGSTOP)
    try:
        stat = Path(f"/proc/{proc.pid}/stat")
        await until(lambda: stat.read_text().rsplit(")", 1)[1].split()[0] == "T", "未暂停客户端")
        for i in range(3):
            await writer.ok("send_message", conversation=group, client_id=5020 + i, text=f"暂停时收到的消息 {i}")
        assert await unread() == 3, "暂停期间的未读数不正确"
    finally:
        proc.send_signal(signal.SIGCONT)
    await until(read, "客户端恢复后没有读到末尾")
    after = await settled(win)
    await capture("resumed")
    assert difference(before, after) > 3000, "恢复后会话正文没有更新"
    print("PASS 静置后暂停客户端，恢复后显示新消息并更新已读")
