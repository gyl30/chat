import argparse
import asyncio
from collections import Counter
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from typing import NamedTuple

from websockets.asyncio.server import serve

from desktop import Gate, until
from fixture import fixture
from ui_compose import check_compose
from ui_receipts import check_receipts
from ui_rich import check_rich


class Controls(NamedTuple):
    username: tuple | None
    group: tuple
    composer: tuple
    directory: tuple
    subscribe: tuple


WEB = Controls((510, 390), (115, 121), (430, 701), (301, 44), (1018, 182))
LAYOUTS = {
    "iced": Controls((190, 228), (108, 118), (483, 714), (301, 59), (1000, 218)),
    "egui": Controls(None, (110, 91), (450, 708), (301, 29), (410, 207)),
    "slint": Controls(None, (110, 91), (450, 710), (301, 29), (999, 162)),
    "gpui": Controls(None, (110, 91), (434, 707), (301, 29), (1020, 180)),
    "gtk": Controls(None, (110, 91), (431, 711), (301, 29), (999, 175)),
    "cxx-qt": Controls(None, (110, 91), (431, 697), (301, 29), (999, 175)),
    "tauri": WEB,
    "dioxus": WEB,
}


THEMES = {"light": "daylight", "dark": "midnight", "xp": "xp", "platinum": "platinum", "aqua": "aqua"}


def check_theme(win, mode, roles):
    source = Path(__file__).resolve().parents[2] / "qt" / "themes" / f"{THEMES[mode]}.json"
    colors = json.loads(source.read_text(encoding="utf-8"))["colors"]
    rgb = subprocess.check_output(["import", "-window", win, "-depth", "8", "rgb:-"], timeout=8)
    pixels = Counter(zip(rgb[::3], rgb[1::3], rgb[2::3]))
    for role in roles:
        color = colors[role]
        count = pixels[tuple(bytes.fromhex(color[1:]))]
        assert count >= 60, f"{mode} 缺少 {role} {color}，仅有 {count} 像素"


def xdo(*args):
    return subprocess.check_output(["xdotool", *map(str, args)], text=True, timeout=4).strip()


def header_pixels(win):
    return subprocess.check_output(
        ["import", "-window", win, "-crop", "315x50+400+34", "-depth", "8", "rgb:-"],
        timeout=5,
    )


async def check_typing_header(win, group, writer, peers, capture):
    initial = header_pixels(win)
    await writer.ok("set_typing", conversation=group, typing=True)
    await until(lambda: header_pixels(win) != initial, "未显示群聊输入提示")
    await capture("typing-one")
    one = header_pixels(win)
    for peer in peers:
        await peer.ok("set_typing", conversation=group, typing=True)
    await until(lambda: header_pixels(win) not in (initial, one), "多人输入时未更新群聊提示")
    await capture("typing-many")
    for peer in peers:
        await peer.ok("set_typing", conversation=group, typing=False)
    await until(lambda: header_pixels(win) == one, "部分成员停输后没有保留仍在输入的成员")
    await writer.ok("set_typing", conversation=group, typing=True)
    await until(lambda: header_pixels(win) == initial, "遗漏停止通知后没有恢复群成员数")
    await capture("typing-expired")


async def exercise(args, proc, gate, writer, reader, direct, group, channel, peers):
    controls = LAYOUTS[args.name]

    def window():
        if proc.returncode is not None:
            raise RuntimeError(f"{args.name} 提前退出 ({proc.returncode})")
        try:
            return xdo("search", "--onlyvisible", "--name", "^Chat").splitlines()[0]
        except (subprocess.CalledProcessError, IndexError):
            return None

    win = await until(window, "找不到聊天窗口")
    xdo("windowfocus", win)

    async def capture(stage):
        await asyncio.sleep(0.65)
        if args.screenshots:
            target = args.screenshots / f"{args.name}-{stage}.png"
            subprocess.run(["import", "-window", win, str(target)], check=True, timeout=8)

    async def click(point):
        if args.check_appearance:
            point = tuple(round(v * 1.25) for v in point)
        xdo("mousemove", "--window", win, *point, "click", 1)
        await asyncio.sleep(0.25)

    async def type_text(value):
        xdo("type", "--delay", 55, value)
        await asyncio.sleep(0.2)

    def requested(method, conversation=None, start=0):
        return any(r.get("method") == method and (
            conversation is None or r.get("params", {}).get("conversation") == conversation
        ) for r in gate.messages[start:])

    await asyncio.sleep(1)
    await capture("login")
    if args.check_theme:
        check_theme(win, args.check_theme, ("canvas", "panel"))
    if args.check_registration:
        register = {
            "iced": (190, 417), "egui": (392, 495), "slint": (540, 523),
            "gpui": (628, 496), "gtk": (680, 545), "cxx-qt": (675, 545),
            "tauri": (620, 540), "dioxus": (620, 540),
        }
        if controls.username:
            await click(controls.username)
        await type_text("previous")
        xdo("key", "Tab")
        await type_text("private")
        await click(register[args.name])
        await capture("registration")
        await type_text("newuser")
        xdo("key", "Tab")
        await type_text("pass")
        xdo("key", "Tab")
        await type_text("wrong")
        xdo("key", "Return")
        await capture("mismatch")
        assert not gate.messages, "密码不一致时不应发出请求"
        xdo("key", "ctrl+a")
        await type_text("pass")
        xdo("key", "Return")
        await until(lambda: requested("sync"), "确认密码后未登录")
        accounts = [r["params"] for r in gate.messages if r.get("method") == "register"]
        assert accounts == [{"username": "newuser", "password": "pass"}]
        print(f"PASS {args.name} 注册确认、密码不一致拦截和账号登录")
        return
    if controls.username:
        await click(controls.username)
    if not args.check_recent and not args.restarted:
        await type_text("b")
    xdo("key", "Tab")
    await asyncio.sleep(0.2)
    if args.check_offline and args.restarted:
        from ui_offline import check_offline
        xdo("key", "Return")
        await check_offline(args.name, win, writer, group, controls, click, type_text, xdo, capture, gate,
                            args.port, args.shown)
        return
    await type_text("pass")
    xdo("key", "Return")
    await until(lambda: requested("sync"), "登录失败")
    if args.check_recent:
        auth = next(r["params"] for r in gate.messages if r["method"] == "authenticate")
        assert auth["username"] == "b"
        print(f"PASS {args.name} 最近账号预填和指定服务端登录")
        return
    await asyncio.sleep(1)
    await click(controls.group)
    await until(lambda: requested("get_messages", group), "未打开群聊")
    async def unread():
        rows = await reader.conversations()
        return next(row["unread"] for row in rows if row["id"] == group)

    async def read():
        return await unread() == 0

    if args.check_appearance:
        await until(read, "缩放后群聊消息没有显示为已读")
    await capture("room")
    if args.check_appearance:
        geometry = dict(line.split("=") for line in xdo("getwindowgeometry", "--shell", win).splitlines())
        width = int(geometry["WIDTH"])
        assert width >= 1300, f"125% 缩放后群聊窗口宽度只有 {width}"
        rgb = subprocess.check_output(["import", "-window", win, "-depth", "8", "rgb:-"], timeout=8)
        jade = sum(172 <= r <= 224 and 211 <= g <= 239 and 189 <= b <= 214 and g > b
                   and g - r >= 12 for r, g, b in zip(rgb[::3], rgb[1::3], rgb[2::3]))
        assert jade > 120000, f"青绿背景仅有 {jade} 像素"
        edges = 0
        for row in range(500, 750):
            offset = (row * width + 1020) * 3 + 1
            green = rgb[offset:offset + 260 * 3:3]
            edges += sum(abs(a - b) >= 5 for a, b in zip(green, green[1:]))
        assert edges > 100, f"青绿背景右下方缺少平铺图案，仅有 {edges} 个边缘像素"
        from ui_wallpaper import check_wallpaper
        check_wallpaper(rgb, width)
        print(f"PASS {args.name} 125% 缩放、登录与打开群聊，窗口宽 {width}，青绿背景 {jade} 像素，图案边缘 {edges} 像素")
        return
    if args.check_theme:
        check_theme(win, args.check_theme, ("canvas", "chat_sidebar", "selected", "bubble_in"))
        print(f"PASS {args.name} {args.check_theme} 主题")
        return
    await until(read, "打开群聊后未读数未清零")
    if args.check_offline:
        from ui_offline import fill
        args.shown = await fill(win, writer, group, controls, click, xdo, capture)
        return
    if args.check_reply:
        from ui_keyboard import check_reply
        await check_reply(args.name, win, writer, group, controls, click, type_text, xdo, capture)
        return
    if args.check_keyboard:
        from ui_keyboard import check_keyboard
        await check_keyboard(args.name, writer, group, controls, click, type_text, xdo, capture, gate)
        return
    if args.check_iced_poll:
        from ui_iced_poll import check_poll
        await check_poll(reader, writer, group, win, click, type_text, xdo, capture, gate)
        return
    if args.check_pin:
        messages = (await reader.ok("get_messages", conversation=group))["messages"]
        mid = messages[0]["id"]
        await reader.ok("pin_group_message", conversation=group, message=mid)
        await capture("pinned")
        start = len(gate.messages)
        await click((535, 112))
        await until(lambda: requested("get_messages", group, start), "没有定位到群置顶消息")
        await capture("located")
        await click((982, 112))
        await until(lambda: requested("unpin_group_message", group, start), "没有请求取消置顶")

        async def unpinned():
            rooms = await writer.conversations()
            return next(r for r in rooms if r["id"] == group)["pinned_message"] is None

        await until(unpinned, "其他成员仍看到置顶消息")
        await capture("unpinned")
        print(f"PASS {args.name} 置顶消息定位、取消置顶和其他成员同步")
        return
    if args.check_desktop:
        await args.desktop.check(window, proc, writer, reader, group)
        print(f"PASS {args.name} 托盘隐藏与恢复、通知点击、未读保护、宿主退出和菜单退出")
        return
    if args.check_sidebar_search:
        from ui_sidebar import check_search
        await check_search(args.name, writer, direct, group, controls, click, type_text, xdo, capture, gate)
        return
    if args.check_posting:
        from ui_sidebar import check_posting
        await check_posting(args.name, writer, reader, direct, controls, click, type_text, xdo, capture, gate, requested)
        return
    if args.check_picture:
        from ui_pictures import check_restored, check_thumbnail
        if args.restarted:
            await check_restored(args.name, win, writer, group, args.data, capture, requested)
        else:
            await check_thumbnail(args.name, win, writer, group, click, xdo, capture, gate, requested)
        return
    if args.check_picture_send:
        from ui_pictures import check_pictures
        await check_pictures(win, writer, group, controls.composer, click, type_text, xdo, capture, gate, requested)
        return
    if args.check_selection:
        from ui_selection import check_selection
        await check_selection(args.name, win, writer, group, read, xdo, capture)
        return
    if args.check_capture:
        from ui_capture import check_capture
        await check_capture(args.name, win, controls.directory[1], xdo, click, capture, requested)
        return
    if args.check_sending:
        from ui_sending import check_sending
        await check_sending(args.name, win, writer, group, direct, controls, click, type_text, xdo, capture, gate, requested)
        return
    if args.check_compose:
        await click(controls.composer)
        await check_compose(args.check_compose, writer, group, requested, type_text, xdo, capture)
        print(f"PASS {args.name} 多行输入与发送 {args.check_compose}")
        return
    if args.check_rich:
        await check_rich(args.name, win, writer, group, read, xdo, click, capture)
        return
    if args.check_tools and args.name == "iced":
        start = len(gate.messages)
        xdo("mousemove", "--window", win, 100, 184, "click", 3)
        await capture("context")
        await click((300, 210))
        await until(lambda: requested("set_conversation_pinned", direct, start), "右键置顶失败")

        async def pinned():
            rooms = await reader.conversations()
            return rooms[0]["id"] == direct and rooms[0]["pinned"]

        await until(pinned, "置顶没有同步至其他设备")
        await capture("pinned")
        assert not requested("get_messages", direct, start), "右键操作意外打开私聊"
        print("PASS iced 右键置顶其他会话后仍停留在群聊")
        return
    if args.check_tools:
        positions = {
            "egui": ((36, 154), 86, 100, 210, (1036, 34)),
            "gpui": ((122, 99), 111, 125, 230, (1036, 34)),
            "gtk": (None, 98, 120, 252, (1036, 42)),
            "cxx-qt": ((124, 200), 125, 140, 283, (839, 62)),
            "slint": ((134, 183), 88, 110, 218, (1028, 40)),
            "tauri": ((110, 220), 109, 130, 281, (1036, 29)),
            "dioxus": ((110, 220), 109, 130, 281, (1036, 29)),
        }
        entry, contacts, search_box, add, close = positions[args.name]
        await click((26, controls.directory[1]))
        if entry is None:
            xdo("key", "Tab", "Return")
            await asyncio.sleep(0.4)
        else:
            await click(entry)
        await capture("tools")
        await click((390, contacts))
        await until(lambda: requested("list_blocked_users"), "联系人没有加载")
        await capture("contacts")
        await writer.ok("send_message", conversation=group, client_id=2301, text="请稍后阅读")
        await click((390, search_box))
        await type_text("user10")
        await click((390, add))
        await capture("lookup")
        assert any(m.get("method") == "search_users" and m["params"]["query"] == "user10"
                   for m in gate.messages), "联系人搜索没有提交准确的输入"
        assert await unread() == 1, "工具页误报已读"
        assert not requested("set_typing"), "工具页输入泄漏到会话"
        await click(close)
        await until(read, "关闭工具页没有恢复已读")
        print(f"PASS {args.name} 联系人、查找用户、输入隔离与已读恢复")
        return
    if args.check_receipts:
        async def switch_room(row, room):
            start = len(gate.messages)
            x, y = controls.group
            await click((x, y + 66 * row))
            await until(lambda: requested("get_messages", room, start), "未切换到预期会话")
            await asyncio.sleep(0.5)

        await check_receipts(win, reader, writer, (group, direct, channel), switch_room, capture)
        print(f"PASS {args.name} 私聊和群聊回执、历史恢复、编辑、离群、重新加入、撤回、频道隐私、翻阅位置")
        return
    if args.check_typing:
        await check_typing_header(win, group, writer, peers, capture)

        def sent():
            return [(r["params"]["conversation"], r["params"]["typing"])
                    for r in gate.messages if r["method"] == "set_typing"]

        assert not sent(), "收取消息或恢复草稿时误报正在输入"
        await click(controls.composer)
        await type_text("abc")
        await until(lambda: sent(), "编辑消息没有通知其他成员")
        assert sent() == [(group, True)], "连续击键未合并为一次输入通知"
        await until(lambda: len(sent()) >= 2, "停止编辑后没有发送停止通知")
        assert sent()[-1] == (group, False)
        await type_text("d")
        await until(lambda: len(sent()) >= 3, "再次输入未发送通知")
        x, y = controls.group
        await click((x, y + 66))
        await until(lambda: requested("get_messages", direct), "未切到私聊")
        await until(lambda: len(sent()) >= 4, "切换会话未撤销输入状态")
        assert sent() == [(group, True), (group, False)] * 2
        await capture("direct")
        initial = header_pixels(win)
        await writer.ok("set_typing", conversation=direct, typing=True)
        await until(lambda: header_pixels(win) != initial, "未显示私聊输入提示")
        await capture("typing-direct")
        await writer.ok("set_typing", conversation=direct, typing=False)
        await until(lambda: header_pixels(win) == initial, "私聊停止输入后未恢复原状态")
        await click(controls.composer)
        await type_text("hello")
        await until(lambda: len(sent()) >= 5, "私聊未发送输入状态")
        xdo("key", "Return")
        await until(lambda: len(sent()) >= 6, "发出消息未撤销输入状态")
        assert sent()[4:] == [(direct, True), (direct, False)]

        await click((x, y + 132))
        await until(lambda: requested("get_messages", channel), "未切到自己的频道")
        await click(controls.composer)
        await type_text("news")
        await until(lambda: len(sent()) >= 7, "所有者编辑时没有通知订阅者")
        xdo("key", "ctrl+a", "BackSpace")
        await until(lambda: len(sent()) >= 8, "清空公告后没有撤销输入提示")
        assert sent()[6:] == [(channel, True), (channel, False)]

        async def delivered():
            await writer.conversations()
            notices = [e["params"] for e in writer.events if e.get("method") == "typing"]
            return [(e["conversation"], e["typing"]) for e in notices if e["user"] == 2] == sent()

        await until(delivered, "对方收到的输入通知与本端发送记录不一致")
        print(f"PASS {args.name} 多人输入、独立停止、过期、连续输入、空闲、切换会话、私聊发送、频道所有者编辑和清空、对端收到通知")
        return
    await click((32, controls.directory[1]))
    xdo("mousemove", "--window", win, 430, 365)
    await capture("account")
    start = len(gate.messages)
    xdo("key", "alt+Down")
    await asyncio.sleep(0.5)
    assert not requested("get_messages", start=start), "主菜单开启时切换了会话"
    xdo("key", "Escape")
    await asyncio.sleep(0.35)
    if args.name == "iced":
        for point, label, client_id in [
            ((435, 180), "选中消息", 2007),
            ((363, 714), "展开附件菜单", 2008),
            ((1005, 714), "打开表情", 2009),
        ]:
            await click(point)
            if client_id == 2009:
                await capture("emoji")
            await writer.ok("send_message", conversation=group, client_id=client_id, text=label)
            await asyncio.sleep(0.8)
            assert await unread() == 1, f"{label}时误标已读"
            xdo("key", "Escape")
            await until(read, f"退出{label}后未恢复已读")
    await click(controls.composer)
    await type_text("draft42")
    await writer.ok("send_message", conversation=group, client_id=2004, text="收到请回复")
    await until(read, "当前会话收到新消息后仍显示未读")
    await capture("incoming")
    with subprocess.Popen(["xmessage", "-title", "FocusProbe", "focus"], stderr=subprocess.DEVNULL) as other:
        try:
            other_id = xdo("search", "--sync", "--onlyvisible", "--name", "^FocusProbe$").splitlines()[0]
            xdo("windowfocus", other_id)
            await asyncio.sleep(0.3)
            await writer.ok("send_message", conversation=group, client_id=2006, text="切回聊天后再标已读")
            await asyncio.sleep(0.8)
            assert await unread() == 1, "窗口失焦时误标已读"
        finally:
            other.terminate()
    xdo("windowfocus", win)
    await until(read, "恢复焦点后未清空已读标记")
    async def switch(key, expected):
        await click(controls.composer)
        start = len(gate.messages)
        xdo("key", key)
        await until(lambda: requested("get_messages", expected, start), f"{key} 未切到会话 {expected}")
        await asyncio.sleep(0.4)

    search = (150, controls.directory[1])
    await click(search)
    await type_text("zzz9")
    await capture("no-results")
    start = len(gate.messages)
    xdo("key", "alt+Down")
    await asyncio.sleep(0.5)
    assert not requested("get_messages", start=start), "筛选无结果时切换了会话"
    await click(search)
    xdo("key", "ctrl+a")
    await type_text("A")
    await capture("filtered")
    await click(controls.group)
    await until(lambda: requested("get_messages", direct, start), "搜索首行没有匹配到私聊")
    await click(search)
    xdo("key", "ctrl+a", "BackSpace")
    await asyncio.sleep(0.5)
    start = len(gate.messages)
    await click(controls.group)
    await until(lambda: requested("get_messages", group, start), "清空搜索后没有恢复群聊")
    await asyncio.sleep(0.5)
    await switch("ctrl+Tab", direct)
    await switch("ctrl+shift+Tab", group)
    await switch("alt+Down", direct)
    await switch("alt+Up", group)
    start = len(gate.messages)
    xdo("key", "alt+Up")
    await asyncio.sleep(0.4)
    assert not requested("get_messages", start=start), "首个会话向上切换不应循环或重新加载"
    x, y = controls.group
    start = len(gate.messages)
    await click((x, y + 74))
    await until(lambda: requested("get_messages", direct, start), "未打开另一会话")
    await asyncio.sleep(0.5)
    start = len(gate.messages)
    await click(controls.group)
    await until(lambda: requested("get_messages", group, start), "未返回群聊")
    await capture("returned")
    await click(controls.composer)
    xdo("key", "End")
    await type_text("ok")
    xdo("key", "Return")

    async def received():
        rows = (await writer.ok("get_messages", conversation=group))["messages"]
        return rows[-1]["text"] == "draft42ok" and rows[-1]["from"] == 2

    await until(received, "另一账号未收到群消息")
    await capture("sent")
    if args.name == "iced":
        await click(controls.composer)
        await type_text("ab")
        xdo("key", "Left")
        await click((1005, 714))
        await click((838, 459))
        await capture("animals")
        await click((718, 498))
        xdo("key", "Return")

        async def received_emoji():
            rows = (await writer.ok("get_messages", conversation=group))["messages"]
            return rows[-1]["text"] == "a🐶b" and rows[-1]["from"] == 2

        await until(received_emoji, "选择表情后没有在光标处插入并恢复焦点")
        await click((1005, 714))
        await capture("recent")
        xdo("key", "Escape")
        await asyncio.sleep(0.3)
        await click((32, 59))
        await click((45, 380))
        await click((392, 602))
        await capture("settings")
        xdo("key", "Escape")
        await asyncio.sleep(0.3)
        await click(controls.composer)
        await type_text("first")
        start = len(gate.messages)
        xdo("key", "Return")
        await asyncio.sleep(0.3)
        assert not requested("send_message", group, start), "启用 Ctrl+Enter 后回车仍会发送"
        await type_text("second")
        xdo("key", "ctrl+Return")

        async def multiline():
            rows = (await writer.ok("get_messages", conversation=group))["messages"]
            return rows[-1]["text"] == "first\nsecond" and rows[-1]["from"] == 2

        await until(multiline, "Ctrl+Enter 未发送完整多行消息")
    for i in range(14):
        await writer.ok("send_message", conversation=group, client_id=2100 + i,
                        text=f"多行消息 {i}\n" * 3)
    await until(read, "位于底部时未跟随连续到达的消息")
    xdo("mousemove", "--window", win, 560, 420, "click", "--repeat", 16, "--delay", 45, 4)
    await asyncio.sleep(0.6)
    await writer.ok("send_message", conversation=group, client_id=2114, text="翻阅历史时保留未读")
    await asyncio.sleep(0.8)
    assert await unread() == 1, "翻阅历史时误标已读"
    xdo("click", "--repeat", 48, "--delay", 45, 5)
    await until(read, "滚回底部后未恢复已读")
    await click(controls.directory)
    if args.name == "iced":
        await click((147, 189))
    await capture("directory")
    await writer.ok("send_message", conversation=group, client_id=2005, text="目录中不标已读")
    await asyncio.sleep(0.8)
    assert await unread() == 1, "浏览频道时误标群消息已读"
    await click(controls.subscribe)
    await until(lambda: requested("get_messages", channel), "未打开订阅的频道")
    rows = (await reader.ok("list_channels", query="项目公告"))["channels"]
    assert len(rows) == 2 and rows[0]["conversation"] == channel
    assert rows[0]["subscribed"] and not rows[1]["subscribed"], rows
    await capture("readonly")
    initial = header_pixels(win)
    await writer.ok("set_typing", conversation=channel, typing=True)
    await until(lambda: header_pixels(win) != initial, "订阅者未看到频道所有者输入状态")
    await capture("typing-channel")
    await writer.ok("set_typing", conversation=channel, typing=False)
    await until(lambda: header_pixels(win) == initial, "输入提示消失后没有恢复频道信息")
    await click(controls.composer)
    await type_text("readonly")
    xdo("key", "Return")
    await asyncio.sleep(0.8)
    assert not requested("send_message", channel), "订阅者界面发出了发布请求"
    assert not requested("set_typing", channel), "订阅者界面发送了输入状态"
    assert proc.returncode is None
    print(f"PASS {args.name} 登录、主菜单、会话筛选、快捷键切换、草稿恢复、前后台已读、历史滚动、群聊读回、同名频道订阅、频道输入提示、只读")


async def run(args, storage=None):
    if args.screenshots:
        args.screenshots.mkdir(parents=True, exist_ok=True)
    server = os.environ.get("CHAT_TEST_SERVER", "target/debug/chat-server")
    async with fixture(server, storage=storage) as (_, login, writer, reader, direct, _):
        members = [1]
        peers = []
        if args.check_typing or args.check_receipts or args.check_tools:
            channel = (await reader.ok("create_channel", title="我的公告"))["conversation"]
            await writer.ok("subscribe_channel", conversation=channel)
            await writer.ok("send_message", conversation=direct, client_id=2020, text="在吗？")
            names = ["user10", "user2", "user20"] if args.check_typing else []
            for user, name in enumerate(names, start=3):
                peer = await login(name, str(user), True)
                await reader.ok("send_friend_request", user=user)
                await peer.ok("respond_friend_request", user=2, accept=True)
                members.append(user)
                peers.append(peer)
        else:
            for name in ["每周设计精选", "项目公告", "项目公告"]:
                channel = (await writer.ok("create_channel", title=name))["conversation"]
                await writer.ok("send_message", conversation=channel, client_id=100 + channel,
                                text="欢迎订阅，周三下午三点见！")
        group = (await reader.ok("create_group", title="产品设计", members=members))["conversation"]
        for i, body in enumerate(["下午一起评审吧。", "新方案放在群文件里了。", "三点见！"]):
            await writer.ok("send_message", conversation=group, client_id=i + 1000, text=body)
        gate = Gate(f"ws://127.0.0.1:{writer.ws.remote_address[1]}/ws")
        async with serve(gate.handle, "127.0.0.1", 0) as proxy:
            args.port = proxy.sockets[0].getsockname()[1]
            url = f"ws://127.0.0.1:{args.port}/ws"
            with tempfile.TemporaryDirectory() as data:
                args.data = Path(data)
                env = dict(os.environ, XDG_DATA_HOME=data, XDG_CONFIG_HOME=data, XDG_CACHE_HOME=data,
                           CHAT_DISABLE_DESKTOP_NOTIFICATIONS="1", CHAT_DISABLE_SYSTEM_TRAY="1",
                           XDG_SESSION_TYPE="x11", GTK_USE_PORTAL="0", GDK_BACKEND="x11",
                           GTK_IM_MODULE="gtk-im-context-simple", XMODIFIERS="@im=none",
                           QT_QPA_PLATFORM="xcb", QT_QUICK_BACKEND="software",
                           SLINT_BACKEND="winit-software", WEBKIT_DISABLE_DMABUF_RENDERER="1",
                           PULSE_SERVER="unix:/nonexistent")
                env.pop("WAYLAND_DISPLAY", None)
                if args.name == "gpui":
                    env["VK_ICD_FILENAMES"] = "/dev/null"
                if args.check_desktop:
                    args.desktop.configure(env)
                if args.check_appearance:
                    config = Path(data) / "chat-rust"
                    config.mkdir(exist_ok=True)
                    for key, value in (("appearance", "light"), ("background", "jade"), ("ui-scale", 125)):
                        (config / f"{key}.json").write_text(json.dumps(value), encoding="utf-8")
                history = Path(data) / "chat-rust" / "recent_accounts.json"
                if args.check_recent:
                    history.parent.mkdir(exist_ok=True)
                    history.write_text(json.dumps({"accounts":["b","a"], "server":"ws://127.0.0.1:1/ws"}))
                if args.check_compose:
                    settings = Path(data) / "chat-rust" / "control_enter.json"
                    settings.parent.mkdir(parents=True, exist_ok=True)
                    settings.write_text(json.dumps(args.check_compose == "ctrl"), encoding="utf-8")
                if args.check_theme:
                    settings = Path(data) / "chat-rust" / "appearance.json"
                    settings.parent.mkdir(exist_ok=True)
                    settings.write_text(json.dumps(args.check_theme), encoding="utf-8")
                for args.restarted in (False, True) if args.check_picture or args.check_offline else (False,):
                    gate.messages.clear()
                    if args.check_offline and args.restarted:
                        proxy.close()
                        await proxy.wait_closed()
                    proc = await asyncio.create_subprocess_exec(args.binary, url, env=env, start_new_session=True)
                    try:
                        await exercise(args, proc, gate, writer, reader, direct, group, channel, peers)
                        if args.check_recent or args.check_registration:
                            accounts = ["b", "a"] if args.check_recent else ["newuser"]
                            expected = {"accounts": accounts, "server": url}
                            await until(lambda: history.exists() and json.loads(history.read_text()) == expected,
                                        "没有保存最近账号")
                    finally:
                        if proc.returncode is None:
                            proc.terminate()
                            try:
                                await asyncio.wait_for(proc.wait(), 4)
                            except asyncio.TimeoutError:
                                proc.kill()
                                await proc.wait()
                        if args.name in ("tauri", "dioxus"):
                            for _ in range(40):
                                try:
                                    os.killpg(proc.pid, 0)
                                except ProcessLookupError:
                                    break
                                await asyncio.sleep(0.05)


async def main(args):
    if args.check_picture or args.check_picture_send:
        from isolated import Store
        store = Store()
        with tempfile.TemporaryDirectory() as data, store.node(Path(data) / "objects") as (api, storage):
            api.create_bucket(Bucket=store.bucket)
            await run(args, storage)
    elif args.check_desktop:
        from ui_desktop import private_desktop
        async with private_desktop() as desktop:
            args.desktop = desktop
            await run(args)
    else:
        await run(args)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="在独立 Xvfb 上驱动真实窗口，检查 RPC 和另一账号读到的内容。")
    parser.add_argument("name", choices=LAYOUTS)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--screenshots", type=Path)
    checks = parser.add_mutually_exclusive_group()
    checks.add_argument("--check-receipts", action="store_true", help="检查消息已读状态和频道隐私")
    checks.add_argument("--check-registration", action="store_true", help="检查注册密码二次确认和登录")
    checks.add_argument("--check-iced-poll", action="store_true", help="检查 Iced 投票创建和多选提交")
    checks.add_argument("--check-recent", action="store_true", help="检查最近账号预填与登录历史保存")
    checks.add_argument("--check-reply", action="store_true", help="检查双击回复和取消引用")
    checks.add_argument("--check-keyboard", action="store_true", help="检查空输入框向上编辑和 Esc 退出会话")
    checks.add_argument("--check-pin", action="store_true", help="检查群聊置顶消息定位和取消置顶")
    checks.add_argument("--check-typing", action="store_true", help="检查多人输入提示和停止通知")
    checks.add_argument("--check-appearance", action="store_true", help="检查 125% 缩放和青绿聊天背景")
    checks.add_argument("--check-compose", choices=("enter", "ctrl"), help="检查换行与指定发送快捷键")
    checks.add_argument("--check-sending", action="store_true", help="检查待发送消息立即显示和切回会话时的内容")
    checks.add_argument("--check-offline", action="store_true", help="检查离线启动、翻阅本机历史和重连后的增量同步")
    checks.add_argument("--check-theme", choices=THEMES, help="只检查登录和群聊主题，跳过收发流程")
    parser.add_argument("--xvfb", action="store_true", help=argparse.SUPPRESS)
    checks.add_argument("--check-selection", action="store_true", help="检查消息正文正反向拖选复制")
    checks.add_argument("--check-sidebar-search", action="store_true", help="检查侧栏全文搜索和消息定位")
    checks.add_argument("--check-posting", action="store_true", help="检查其他设备拉黑和解除拉黑后的发言权限")
    checks.add_argument("--check-picture", action="store_true", help="用隔离对象存储检查聊天中直接显示图片")
    checks.add_argument("--check-picture-send", action="store_true", help="用隔离对象存储检查 Iced 发送图片和说明")
    checks.add_argument("--check-capture", action="store_true", help="检查截图和框选预览")
    checks.add_argument("--check-rich", action="store_true", help="检查 Markdown 链接确认和复制地址")
    checks.add_argument("--check-tools", action="store_true", help="检查工具页或 Iced 右键菜单")
    checks.add_argument("--check-desktop", action="store_true", help="在私有 D-Bus 上检查托盘和通知唤回")
    options = parser.parse_args()
    if options.check_iced_poll and options.name != "iced":
        parser.error("--check-iced-poll 适用于 Iced")
    if options.check_picture_send and options.name != "iced":
        parser.error("--check-picture-send 适用于 Iced")
    if not options.xvfb:
        screen = "1920x1200" if options.check_appearance else "1280x840"
        os.execvp("xvfb-run", ["xvfb-run", "-a", "-s", f"-screen 0 {screen}x24 -nolisten tcp",
                              sys.executable, "-B", __file__, *sys.argv[1:], "--xvfb"])
    asyncio.run(main(options))
