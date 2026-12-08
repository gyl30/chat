import asyncio
import ctypes
from pathlib import Path
import sys
import tempfile

from desktop import Desktop, until
from fixture import fixture
from isolated_x11 import run_x11


async def drag(start, end):
    x11 = ctypes.CDLL("libX11.so.6")
    xtst = ctypes.CDLL("libXtst.so.6")
    x11.XOpenDisplay.restype = ctypes.c_void_p
    display = ctypes.c_void_p(x11.XOpenDisplay(None))
    assert display
    try:

        async def motion(x, y):
            xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
            x11.XSync(display, 0)
            await asyncio.sleep(0.1)

        await motion(*start)
        xtst.XTestFakeButtonEvent(display, 1, 1, 0)
        await motion(start[0] + 18, start[1])
        await motion(start[0] + 24, start[1])
        await motion(*end)
        await motion(end[0] + 2, end[1])
        xtst.XTestFakeButtonEvent(display, 1, 0, 0)
        x11.XSync(display, 0)
    finally:
        x11.XCloseDisplay(display)


async def run(probe):
    async with fixture() as (_, login, a, b, dm, _pid):
        await a.ok("create_conversation_folder", name="工作")
        f = (await a.ok("get_conversations"))["folders"][0]["id"]
        g = (await a.ok("create_group", title="研发", members=[2]))["conversation"]

        async def room_state(room):
            return next(
                c
                for c in (await a.ok("get_conversations"))["conversations"]
                if c["id"] == room
            )

        with tempfile.TemporaryDirectory() as home:
            url = f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws"
            gui = Desktop()

            async def start():
                await gui.start(probe, Path(home), url, native=True, platform="xcb")
                await gui.wait("filter", lambda r: "工作" in r["names"])

            anchor = (
                await a.ok(
                    "send_message", conversation=dm, text="引用目标", client_id=401
                )
            )["id"]
            await start()
            try:
                await gui.call("select", conv=dm)
                await gui.wait(
                    "state", lambda r: any(m["id"] == anchor for m in r["rows"])
                )
                assert (await gui.call("reply_to", id=anchor))["reply"]
                await gui.call("draft", text="保留草稿")
                frm = (await gui.call("sidebar_action", conversation=g))["point"]
                dest = (await gui.call("sidebar_action", folder=f))["point"]
                await drag(frm, dest)

                async def moved():
                    return (await room_state(g))["folder"] == f

                await until(moved, "native drag must update server folder")
                state = await gui.call("state")
                assert state["conv"] == dm and state["draft"] == "保留草稿", state
                for cid, scope, action in [
                    (1, {"conversation": g}, "标为已读"),
                    (2, {"folder": f}, "本分组标为已读"),
                    (3, {}, "所有会话标为已读"),
                ]:
                    await b.ok(
                        "send_message", conversation=g, text="待标读", client_id=cid
                    )
                    assert (await room_state(g))["unread"] > 0
                    await gui.wait("reading", lambda r: r.get("folderCounts", {}).get("工作", 0) > 0)
                    await gui.call("sidebar_action", action=action, **scope)

                    async def read():
                        return (await room_state(g))["unread"] == 0

                    await until(read, action)
                await gui.call(
                    "sidebar_action",
                    conversation=g,
                    action="移动到分组",
                    destination="未分组",
                )

                async def ungrouped():
                    return (await room_state(g))["folder"] == 0

                await until(ungrouped, "context menu move back to default")
                await gui.wait(
                    "sidebar_action", lambda r: r.get("membership") == 0, conversation=g
                )
                await gui.call(
                    "sidebar_action",
                    conversation=g,
                    action="移动到分组",
                    destination="工作",
                )
                await until(moved, "context menu move back to work")
                await gui.wait(
                    "sidebar_action", lambda r: r.get("membership") == f, conversation=g
                )
                state = await gui.call("state")
                assert (
                    state["draft"] == "保留草稿"
                    and state["reply"]
                    and state["conv"] == dm
                ), state
                await gui.call("sidebar_action", folder=f, open=True)
                folder_menu = await gui.wait("message_menu", lambda menu: menu.get("open"))
                assert "会话列表" in folder_menu["actions"] and "所有会话标为已读" not in folder_menu["actions"], folder_menu
                await gui.call("message_menu", action="本分组标为已读")
                await gui.wait("message_menu", lambda menu: not menu.get("open"))

                await gui.call("sidebar_action", conversation=g, open=True)
                menu = await gui.wait(
                    "message_menu", lambda menu: "标记未读" in menu.get("actions", [])
                )
                assert "标为已读" not in menu["actions"], menu
                await a.ok("set_unread_mark", conversation=g, marked=True)
                await a.ok("set_conversation_pinned", conversation=g, pinned=True)
                menu = await gui.wait(
                    "message_menu",
                    lambda menu: {"清除未读标记", "取消置顶"} <= set(menu.get("actions", [])),
                )
                assert "标为已读" not in menu["actions"], menu
                await b.ok("send_message", conversation=g, text="真正的未读", client_id=4)
                await gui.wait(
                    "message_menu",
                    lambda menu: {"标为已读", "清除未读标记"} <= set(menu.get("actions", [])),
                )
                await gui.call("message_menu", action="清除未读标记")

                async def unmarked():
                    state = await room_state(g)
                    return not state["marked_unread"] and state["unread"] == 1

                await until(unmarked, "manual marker clears without moving the read position")
                await gui.call("sidebar_action", conversation=g, open=True)
                await gui.wait(
                    "message_menu",
                    lambda menu: {"标为已读", "标记未读"} <= set(menu.get("actions", [])),
                )
                await gui.call("message_menu", action="标为已读")

                async def read():
                    return (await room_state(g))["unread"] == 0

                await until(read, "mark as read advances the read position")
                await gui.call("sidebar_action", conversation=g, action="取消置顶")

                async def unpinned():
                    return not (await room_state(g))["pinned"]

                await until(unpinned, "menu clears the remote pin")
                print("PASS open conversation menu follows cross-device read and pin changes", flush=True)
                await b.ok("send_message", conversation=g, text="免打扰未读", client_id=5)
                await gui.wait("reading", lambda r: r.get("folderCounts", {}).get("工作") == 1)
                await a.ok("set_notification_level", conversation=g, level=2, until=0)
                await gui.wait("reading", lambda r: r.get("folderCounts", {}).get("工作") == 0)
                assert (await room_state(g))["unread"] == 1
                await gui.call("toggle_folder", folder=f)
                await gui.stop()
                await start()
                assert "研发" not in (await gui.call("filter"))["names"]
                assert (await gui.call("filter", query="研发"))["names"] == ["研发"]
                await gui.call("filter", query="")

                async def folders():
                    return [x["id"] for x in (await a.ok("get_conversations"))["folders"]]

                await gui.call("sidebar_action", folder=f, action="删除分组")
                await gui.wait("confirm", lambda r: r["open"], cancel=True)
                await gui.wait("confirm", lambda r: not r["open"])
                await asyncio.sleep(0.5)
                assert await folders() == [f]
                await gui.call("sidebar_action", folder=f, action="删除分组")
                await gui.wait("confirm", lambda r: r["open"])

                async def deleted():
                    return await folders() == []

                await until(deleted, "confirmed folder deletion")
            finally:
                await gui.stop()
        print(
            "PASS native Xvfb drag and context-menu moves, retained chat/draft/reply, three read menus, muted folder unread, restart/collapse, confirmed folder deletion"
        )


if __name__ == "__main__":
    script = "import asyncio; from folder_interaction import run; asyncio.run(run(sys.argv[1]))"
    with tempfile.TemporaryDirectory(prefix="chat-folder-x11-") as private:
        sys.exit(run_x11(Path(private), script, sys.argv[1]))
