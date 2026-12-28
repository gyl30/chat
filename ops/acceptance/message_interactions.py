import asyncio
from contextlib import AsyncExitStack
import ctypes
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile

from websockets.asyncio.server import serve

from desktop import Desktop, Gate, until
from isolated import Store, chat, login
from isolated_x11 import run_x11


class Keyboard:
    def __init__(self):
        self.x11 = ctypes.CDLL("libX11.so.6")
        self.xtst = ctypes.CDLL("libXtst.so.6")
        self.x11.XOpenDisplay.restype = ctypes.c_void_p
        self.x11.XStringToKeysym.restype = ctypes.c_ulong
        self.x11.XKeysymToKeycode.restype = ctypes.c_ubyte
        self.display = ctypes.c_void_p(self.x11.XOpenDisplay(None))
        assert self.display

    def click(self, point):
        self.xtst.XTestFakeMotionEvent(self.display, -1, *point, 0)
        self.xtst.XTestFakeButtonEvent(self.display, 1, 1, 0)
        self.xtst.XTestFakeButtonEvent(self.display, 1, 0, 0)
        self.x11.XSync(self.display, 0)

    def press(self, *names):
        codes = [
            self.x11.XKeysymToKeycode(self.display, self.x11.XStringToKeysym(n.encode()))
            for n in names
        ]
        for code in codes:
            self.xtst.XTestFakeKeyEvent(self.display, code, 1, 0)
        for code in reversed(codes):
            self.xtst.XTestFakeKeyEvent(self.display, code, 0, 0)
        self.x11.XSync(self.display, 0)


async def run(root, probe, screenshots=None):
    db = root / "chat.sqlite"
    with Store().node(root / "silo") as (_, storage), chat(db, storage) as url:
        async with AsyncExitStack() as stack:
            other = await login(stack, url, "a", "a", True)
            peer = await login(stack, url, "b", "b", True)
            await peer.ok("send_friend_request", user=1)
            await other.ok("respond_friend_request", user=2, accept=True)
            direct = (await other.ok("open_direct_conversation", user=2))[
                "conversation"
            ]
            group = (await peer.ok("create_group", title="消息操作验证", members=[1]))[
                "conversation"
            ]
            gate = Gate(url)
            proxy = await stack.enter_async_context(serve(gate.handle, "127.0.0.1", 0))
            ui = Desktop()
            stack.push_async_callback(ui.stop)
            await ui.start(
                probe,
                root / "desktop",
                f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws",
                native=True,
                platform="xcb",
            )

            async def select(room):
                await ui.wait("select", lambda state: state["ok"], conv=room)
                await ui.wait("state", lambda state: state["conv"] == room)

            async def wait_text(mid, text):
                await ui.wait(
                    "state", lambda state: {"id": mid, "text": text} in state["rows"]
                )

            async def open_edit(mid):
                await ui.call("message_menu", open=mid)
                await ui.wait(
                    "message_menu", lambda menu: "编辑" in menu.get("actions", [])
                )
                await ui.call("message_menu", action="编辑")
                await ui.wait("edit_message_dialog", lambda dialog: dialog["open"])

            async def screenshot(name):
                if screenshots:
                    window = await ui.call("desktop_environment")
                    subprocess.run(
                        [
                            "import",
                            "-window",
                            hex(window["modalId"]),
                            str(screenshots / name),
                        ],
                        check=True,
                    )

            async def edit_cases():
                remote = Desktop()
                stack.push_async_callback(remote.stop)
                await remote.start(probe, root / "second-device", url)
                await remote.wait("select", lambda state: state["ok"], conv=direct)
                await select(direct)
                await ui.call("draft", text="未发送的原会话草稿", focus=True)
                ids = []
                for n in range(27):
                    row = await other.ok(
                        "send_message",
                        conversation=direct,
                        client_id=90300 + n,
                        text=f"消息 {n}",
                    )
                    ids.append(row["id"])
                mid = ids[10]
                await wait_text(ids[-1], "消息 26")
                await ui.call("reading", inspect=mid, atY=100)

                def edits():
                    return [
                        request
                        for request in gate.messages
                        if request["method"] == "edit_message"
                    ]

                async def edit_remotely(mid, text):
                    await other.ok(
                        "edit_message", conversation=direct, message=mid, text=text
                    )
                    await wait_text(mid, text)

                focus_before = await ui.call("desktop_environment")
                await open_edit(mid)
                before = await ui.call("reading")
                await remote.wait(
                    "state",
                    lambda state: {"id": mid, "text": "消息 10"} in state["rows"],
                )
                await remote.call("message_menu", open=mid)
                await remote.wait(
                    "message_menu", lambda menu: "编辑" in menu.get("actions", [])
                )
                await remote.call("message_menu", action="编辑")
                await remote.wait("edit_message_dialog", lambda dialog: dialog["open"])
                await remote.call("edit_message_dialog", text="其他设备第一次保存")
                await wait_text(mid, "其他设备第一次保存")
                assert (await ui.call("edit_message_dialog"))["text"] == "消息 10"
                await ui.call("edit_message_dialog", save=True)
                await ui.wait("edit_message_dialog", lambda dialog: not dialog["open"])
                assert not edits()
                assert (await ui.call("state"))["draft"] == "未发送的原会话草稿"
                after = await ui.call("reading")
                assert (before["topId"], before["offset"]) == (
                    after["topId"],
                    after["offset"],
                ), (before, after)
                focus = await ui.call("desktop_environment")
                assert not focus.get("modalId") and focus["windowFocus"], focus
                print(
                    f"PASS unchanged editor, draft and reading anchor preserved, "
                    f"window focus {focus_before['windowFocus']} -> {focus['windowFocus']}, active focus={focus['focus']!r}",
                    flush=True,
                )

                await open_edit(mid)
                await edit_remotely(mid, "其他设备第二次保存")
                await ui.call("edit_message_dialog", text="本机待保存的正文")
                await ui.wait("confirm", lambda dialog: dialog["open"], accept=False)
                await screenshot("edit-conflict.png")
                await ui.call("confirm", cancel=True)
                edit = await ui.wait(
                    "edit_message_dialog", lambda dialog: dialog["open"]
                )
                assert edit["text"] == "本机待保存的正文" and not edits(), edit
                await ui.call("edit_message_dialog", save=True)
                await ui.wait("confirm", lambda dialog: dialog["open"], accept=False)
                await ui.call("confirm", accept=True)
                await wait_text(mid, "本机待保存的正文")
                assert len(edits()) == 1, edits()
                with sqlite3.connect(db) as sql:
                    assert sql.execute(
                        "SELECT body FROM messages WHERE id=?", (mid,)
                    ).fetchone() == ("本机待保存的正文",)

                await open_edit(mid)
                await edit_remotely(mid, "其他设备第三次保存")
                await ui.call("edit_message_dialog", text="确认期间收到撤回的内容")
                await ui.wait("confirm", lambda dialog: dialog["open"], accept=False)
                await other.ok("delete_message", conversation=direct, message=mid)
                edit = await ui.wait(
                    "edit_message_dialog",
                    lambda dialog: dialog["open"] and not dialog["saveEnabled"],
                )
                assert (
                    "撤回" in edit["reason"]
                    and edit["text"] == "确认期间收到撤回的内容"
                ), edit
                await screenshot("edit-recalled.png")
                copied = await ui.call("edit_message_dialog", copy=True)
                assert copied["clipboard"] == edit["text"], copied
                await ui.call("edit_message_dialog", save=True)
                assert len(edits()) == 1, edits()
                await ui.call("edit_message_dialog", close=True)
                assert (await ui.call("state"))["draft"] == "未发送的原会话草稿"

                await open_edit(ids[12])
                await ui.call(
                    "edit_message_dialog", text="清空前输入的内容", save=False
                )
                await other.ok("clear_history", conversation=direct, through=ids[12])
                edit = await ui.wait(
                    "edit_message_dialog",
                    lambda dialog: dialog["open"] and not dialog["saveEnabled"],
                )
                assert (
                    "清空" in edit["reason"] and edit["text"] == "清空前输入的内容"
                ), edit
                await screenshot("edit-cleared.png")
                await ui.call("edit_message_dialog", close=True)
                assert (await ui.call("state"))["draft"] == "未发送的原会话草稿"

                await open_edit(ids[14])
                await ui.call(
                    "edit_message_dialog", text="离开会话前输入的内容", save=False
                )
                await other.ok("hide_conversation", conversation=direct)
                await ui.wait("state", lambda state: state["conv"] == 0)
                edit = await ui.wait(
                    "edit_message_dialog",
                    lambda dialog: dialog["open"] and not dialog["saveEnabled"],
                )
                assert (
                    "会话" in edit["reason"]
                    and edit["text"] == "离开会话前输入的内容"
                    and len(edits()) == 1
                ), edit
                await ui.call("edit_message_dialog", close=True)

                await select(group)
                group_message = (
                    await other.ok(
                        "send_message",
                        conversation=group,
                        client_id=90400,
                        text="群聊消息",
                    )
                )["id"]
                await wait_text(group_message, "群聊消息")
                await open_edit(group_message)
                await ui.call(
                    "edit_message_dialog", text="移出群前输入的内容", save=False
                )
                await peer.ok("remove_group_member", conversation=group, user=1)
                edit = await ui.wait(
                    "edit_message_dialog",
                    lambda dialog: dialog["open"] and not dialog["saveEnabled"],
                )
                assert (
                    "会话" in edit["reason"]
                    and edit["text"] == "移出群前输入的内容"
                    and len(edits()) == 1
                ), edit
                await ui.call("edit_message_dialog", close=True)
                print(
                    "PASS conflict return, overwrite, withdrawal, clear, hidden room and lost membership",
                    flush=True,
                )

            async def menu_cases():
                upload_room = (
                    await peer.ok("create_group", title="上传菜单验证", members=[1])
                )["conversation"]
                filename = "menu-upload.bin"
                path = root / filename
                path.write_bytes(b"isolated menu upload")
                await select(direct)
                gate.hold.add("begin_attachment")
                await ui.call("queue_file", conv=direct, path=str(path))
                await gate.caught("begin_attachment")
                await ui.call("message_menu", open=0)
                await ui.wait(
                    "message_menu", lambda menu: "取消上传" in menu.get("actions", [])
                )
                await select(upload_room)
                await ui.wait("message_menu", lambda menu: not menu.get("open"))
                await select(direct)
                await ui.wait("multi", lambda view: view["pending"] == 1)
                await ui.call("message_menu", open=0)
                await ui.wait(
                    "message_menu", lambda menu: "取消上传" in menu.get("actions", [])
                )
                await other.ok("hide_conversation", conversation=direct)
                await ui.wait("state", lambda state: state["conv"] == 0)
                await ui.wait("message_menu", lambda menu: not menu.get("open"))
                assert not any(
                    r["method"] == "cancel_attachment" for r in gate.messages
                )
                with sqlite3.connect(db) as sql:
                    row = sql.execute(
                        "SELECT client_id FROM attachment_uploads WHERE conversation=?",
                        (direct,),
                    ).fetchone()
                assert row
                entry = f"会话 #{direct} · {filename}"
                local = await ui.call("recover_local")
                assert entry in local["rows"], local

                async def global_action(action, method):
                    result = await ui.call("recover_local", row=entry, action=action)
                    assert result["triggered"], result
                    await until(
                        lambda: any(
                            r["method"] == method and r["params"]["upload"] == row[0]
                            for r in gate.messages
                        ),
                        f"{method} from global local task menu",
                    )

                await global_action("暂停上传", "pause_attachment")
                await gate.release("begin_attachment")
                await ui.wait(
                    "transfers",
                    lambda tasks: any(
                        filename in label for label in tasks["resumable"]
                    ),
                )
                resume_methods = {"begin_attachment", "resume_attachment"}
                gate.hold.update(resume_methods)
                resume_start = len(gate.messages)
                result = await ui.call("recover_local", row=entry, action="继续上传")
                assert result["triggered"], result
                await until(
                    lambda: any(
                        r["method"] in resume_methods
                        and r["params"].get("upload", r["params"].get("client_id"))
                        == row[0]
                        for r in gate.messages[resume_start:]
                    ),
                    "same upload resumed from global local task menu",
                )
                await until(
                    lambda: any(method in resume_methods for method, _ in gate.held),
                    "renewed upload grant",
                )
                await global_action("取消上传", "cancel_attachment")
                for method in resume_methods:
                    await gate.release(method)

                await select(upload_room)
                gate.hold.add("begin_attachment")
                await ui.call("queue_file", conv=upload_room, path=str(path))
                await gate.caught("begin_attachment")
                await ui.call("message_menu", open=0)
                await ui.wait(
                    "message_menu", lambda menu: "暂停上传" in menu.get("actions", [])
                )
                await ui.call("message_menu", action="暂停上传")
                await until(
                    lambda: any(
                        r["method"] == "pause_attachment"
                        and r["params"]["upload"] != row[0]
                        for r in gate.messages
                    ),
                    "visible upload paused",
                )
                await gate.release("begin_attachment")
                await ui.wait(
                    "transfers", lambda transfers: bool(transfers["resumable"])
                )
                await ui.call("message_menu", open=0)
                await ui.wait(
                    "message_menu", lambda menu: "继续上传" in menu.get("actions", [])
                )
                await peer.ok("remove_group_member", conversation=upload_room, user=1)
                await ui.wait("state", lambda state: state["conv"] == 0)
                await ui.wait("message_menu", lambda menu: not menu.get("open"))
                assert not any(
                    r["method"] == "resume_attachment"
                    and r["params"]["upload"] != row[0]
                    for r in gate.messages
                )
                print(
                    "PASS stale upload menus closed on switch, hide and removal; hidden task paused, resumed and cancelled globally",
                    flush=True,
                )

                await other.ok("open_direct_conversation", user=2)
                await peer.ok(
                    "send_message",
                    conversation=direct,
                    client_id=90299,
                    text="重新显示会话",
                )
                await select(direct)
                await ui.call("upload_dialog", open=True)
                await ui.wait("upload_dialog", lambda dialog: dialog["open"])
                await other.ok("hide_conversation", conversation=direct)
                await ui.wait("state", lambda state: state["conv"] == 0)
                await ui.wait("upload_dialog", lambda dialog: not dialog["open"])
                start = len(gate.messages)
                await ui.call("upload_dialog", path=str(path))
                assert not any(r["method"] == "begin_attachment" for r in gate.messages[start:])
                print("PASS remote hide dismisses the attachment chooser before it can send", flush=True)
                await peer.ok("send_message", conversation=direct, client_id=90399, text="再次显示会话")
                await select(direct)

            async def keyboard_cases():
                keys = Keyboard()
                await peer.ok("create_group", title="键盘相邻", members=[1])
                group = (await peer.ok("create_group", title="键盘验证", members=[1]))["conversation"]
                for n in range(40):
                    await peer.ok("send_message", conversation=group, client_id=90500 + n, text=f"键盘 {n}")
                await select(direct)
                point = (await ui.wait("sidebar_action", lambda row: "point" in row, conversation=group))["point"]
                keys.click(point)
                await ui.wait("state", lambda state: state["conv"] == group)
                await ui.wait("reading", lambda state: state["ready"])
                await ui.wait("desktop_environment", lambda env: env["focus"] == "messageEdit")
                for name in "ok":
                    keys.press(name)
                await ui.wait("state", lambda state: state["draft"] == "ok")
                print("PASS clicking a conversation lets the user type immediately", flush=True)
                rows = (await ui.call("state"))["rows"]
                assert (await ui.call("reply_to", id=rows[-1]["id"]))["reply"]
                keys.press("Escape")
                await ui.wait("state", lambda state: not state["reply"] and state["draft"] == "ok")
                print("PASS Esc in the composer cancels the reply and keeps the draft", flush=True)
                top = (await ui.call("reading"))["topId"]
                keys.press("Page_Up")
                await ui.wait("reading", lambda state: state["topId"] < top)
                assert (await ui.call("desktop_environment"))["focus"] == "messageEdit"
                print("PASS PageUp in the composer scrolls history without moving focus", flush=True)

                def center(env, name):
                    x, y, w, h = env[name]
                    return x + w // 2, y + h // 2

                env = await ui.wait("desktop_environment", lambda env: len(env["historyDownButton"]) == 4)
                paged = (await ui.wait("reading", lambda state: state["ready"]))["topId"]
                keys.click(center(env, "historyDownButton"))
                await ui.wait("reading", lambda state: state["topId"] > paged)
                assert (await ui.call("desktop_environment"))["focus"] == "messageEdit"
                keys.click(center(env, "chatHeaderButton"))
                await ui.wait("desktop_environment", lambda env: "modalId" in env)
                for _ in range(10):
                    keys.press("Escape")
                    await asyncio.sleep(0.5)
                    if "modalId" not in await ui.call("desktop_environment"):
                        break
                env = await ui.wait("desktop_environment", lambda env: "modalId" not in env)
                assert env["windowFocus"] == "messageEdit", env
                print("PASS header and latest-message buttons leave typing focus in the composer", flush=True)

                await other.ok("send_message", conversation=group, client_id=90600, text="我最后发的一条")
                await ui.wait("state", lambda state: state["rows"][-1]["text"] == "我最后发的一条")
                await ui.call("draft", text="")
                keys.click(center(await ui.call("desktop_environment"), "editor"))
                await ui.wait("desktop_environment", lambda env: env["focus"] == "messageEdit")
                keys.press("Up")
                edit = await ui.wait("edit_message_dialog", lambda dialog: dialog["open"])
                assert edit["text"] == "我最后发的一条", edit
                await ui.call("edit_message_dialog", close=True)
                await ui.wait("edit_message_dialog", lambda dialog: not dialog["open"])
                print("PASS Up in an empty composer edits the latest own message", flush=True)

                env = await ui.wait("desktop_environment", lambda env: len(env.get("message", [])) == 4)
                x, y, w, h = env["message"]
                row = next(r for r in (await ui.call("state"))["rows"] if r["id"] == env["messageId"])
                blank = (x + w * 3 // 4, y + h // 2) if row["text"].startswith("键盘") else (x + w // 4, y + h // 2)
                keys.click(blank)
                await asyncio.sleep(0.1)
                keys.click(blank)
                await ui.wait("state", lambda state: state["reply"])
                print("PASS double-clicking a message starts a reply", flush=True)

                await ui.wait("desktop_environment", lambda env: env["focus"] == "messageEdit")
                keys.press("Escape")
                await ui.wait("state", lambda state: not state["reply"] and state["conv"] == group)
                keys.press("Escape")
                await ui.wait("state", lambda state: state["conv"] == 0)
                print("PASS Esc first cancels the reply, then closes the conversation", flush=True)

                await select(group)

                async def switched():
                    for _ in range(15):
                        await asyncio.sleep(0.2)
                        conv = (await ui.call("state"))["conv"]
                        if conv not in (0, group):
                            return conv
                    return None

                keys.press("Control_L", "Tab")
                forward = True
                moved = await switched()
                if moved is None:
                    forward = False
                    keys.press("Control_L", "Shift_L", "Tab")
                    moved = await switched()
                assert moved, "adjacent conversation"
                keys.press(*(("Control_L", "Shift_L", "Tab") if forward else ("Control_L", "Tab")))
                await ui.wait("state", lambda state: state["conv"] == group)
                keys.press("Alt_L", "Down" if forward else "Up")
                await ui.wait("state", lambda state: state["conv"] == moved)
                print("PASS Ctrl+Tab / Ctrl+Shift+Tab and Alt+arrows switch to adjacent conversations", flush=True)

            await menu_cases()
            await edit_cases()
            await keyboard_cases()


if __name__ == "__main__":
    if len(sys.argv) > 3:
        asyncio.run(
            run(
                Path(sys.argv[1]),
                sys.argv[2],
                Path(sys.argv[3]) if sys.argv[3] else None,
            )
        )
    else:
        with tempfile.TemporaryDirectory(prefix="chat-message-interactions-") as tmp:
            raise SystemExit(
                run_x11(
                    Path(tmp),
                    "import runpy; runpy.run_path(sys.argv.pop(1), run_name='__main__')",
                    Path(__file__),
                    tmp,
                    sys.argv[1],
                    sys.argv[2] if len(sys.argv) == 3 else "",
                )
            )
