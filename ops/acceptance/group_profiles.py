import asyncio
import base64
import ctypes
import struct
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path

from desktop import Desktop
from fixture import fixture
from isolated_x11 import run_x11


def png(rgb, extent=256):
    def chunk(kind, data):
        return (
            struct.pack(">I", len(data))
            + kind
            + data
            + struct.pack(">I", zlib.crc32(kind + data))
        )

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">2I5B", extent, extent, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress((b"\0" + bytes(rgb) * extent) * extent))
        + chunk(b"IEND", b"")
    )


async def prepare_avatar(client, data, **scope):
    key = (await client.ok("begin_avatar_upload", size=len(data), **scope))["upload"]
    for offset in range(0, len(data), 32768):
        await client.ok(
            "upload_avatar_chunk",
            upload=key,
            offset=offset,
            data=base64.b64encode(data[offset : offset + 32768]).decode(),
        )
    return key


def click(point):
    x11 = ctypes.CDLL("libX11.so.6")
    xtst = ctypes.CDLL("libXtst.so.6")
    x11.XOpenDisplay.restype = ctypes.c_void_p
    display = ctypes.c_void_p(x11.XOpenDisplay(None))
    assert display
    try:
        xtst.XTestFakeMotionEvent(display, -1, *point, 0)
        xtst.XTestFakeButtonEvent(display, 1, 1, 0)
        xtst.XTestFakeButtonEvent(display, 1, 0, 0)
        x11.XSync(display, 0)
    finally:
        x11.XCloseDisplay(display)


async def check_announcement(gui, owner, group, screenshots):
    async def preview(text, *, clipped=None):
        await owner.ok("set_group_announcement", conversation=group, text=text)
        return await gui.wait(
            "group_profile",
            lambda state: state["announcement"] == text
            and (clipped is None or state["readAnnouncement"] == clipped),
        )

    def capture(name, state):
        if screenshots:
            subprocess.run(
                ["import", "-window", hex(state["windowId"]), str(screenshots / f"{name}.png")],
                check=True,
            )

    state = await gui.call("group_profile")
    capture("01-short", state)
    assert state["announcementHeading"] and state["announcementVisible"] and not state["readAnnouncement"], state
    await gui.call("group_profile", manage=True)
    state = await gui.wait("group_profile", lambda state: state["createInvite"])
    assert not state["copyInvite"] and not state["revokeInvite"], state
    capture("02-invite-absent", state)
    await gui.call("group_profile", createInvite=True)
    state = await gui.wait("group_profile", lambda state: state["copyInvite"])
    assert state["revokeInvite"] and not state["createInvite"], state
    capture("03-invite-present", state)
    await gui.call("group_profile", revokeInvite=True)
    state = await gui.wait("group_profile", lambda state: state["createInvite"])
    assert not state["copyInvite"] and not state["revokeInvite"], state
    await gui.call("group_profile", back=True)
    state = await preview("", clipped=False)
    assert not any(state[key] for key in ("announcementHeading", "announcementVisible", "readAnnouncement")), state
    capture("04-empty", state)
    await gui.call("group_profile", manage=True)
    assert not (await gui.call("group_profile"))["clearAnnouncement"]
    await gui.call("group_profile", back=True)

    last_fitting = ""
    for count in range(1, 17):
        text = "\n".join(["公告预览边界"] * count)
        state = await preview(text)
        clipped = state["announcementNaturalHeight"] > state["announcementLimit"]
        state = await gui.wait(
            "group_profile",
            lambda state: state["readAnnouncement"] == clipped
            and state["announcementHeight"] == min(state["announcementNaturalHeight"], state["announcementLimit"]),
        )
        if clipped:
            assert last_fitting, state
            capture("06-first-clipped", state)
            if screenshots:
                click(state["readAnnouncementPoint"])
            else:
                await gui.call("group_profile", readAnnouncement=True)
            await gui.wait("group_profile", lambda state: state.get("fullAnnouncement") == text)
            await gui.call("group_profile", closeAnnouncement=True)
            break
        last_fitting = text
    else:
        raise AssertionError("announcement never exceeded the preview height")
    capture("05-last-fitting", await preview(last_fitting, clipped=False))

    await gui.call("group_profile", width=360)
    responsive = "公告预览会根据窗口宽度重新换行。" * 15
    state = await preview(responsive, clipped=True)
    capture("07-narrow", state)
    await gui.call("group_profile", dark=True)
    state = await gui.call("group_profile")
    assert state["readAnnouncement"], state
    capture("08-narrow-dark", state)
    await gui.call("group_profile", width=840)
    state = await gui.wait("group_profile", lambda state: not state["readAnnouncement"])
    capture("09-wide-dark", state)
    await gui.call("group_profile", width=360)
    await gui.wait("group_profile", lambda state: state["readAnnouncement"])
    uninterrupted = "W" * 160
    state = await preview(uninterrupted, clipped=True)
    assert state["announcementWidth"] <= 360, state
    capture("10-unbroken-text", state)
    await gui.call("group_profile", width=464, dark=False)
    await preview("独立公告", clipped=False)
    print("PASS live announcement and invite changes, empty/short/limit/long, width and theme", flush=True)


async def main(probe, screenshots=None):
    async with fixture() as (_, login, a, b, dm, _pid):
        outsider = await login("stranger", "c", True)
        g = (await a.ok("create_group", title="研发", members=[2]))["conversation"]
        assert g == 2
        red, blue = png((255, 0, 0)), png((0, 0, 255))
        await b.ok("finish_avatar_upload", upload=await prepare_avatar(b, red))
        await b.ok("set_user_profile", nickname="设计师", signature="")
        await a.ok("set_friend_remark", user=2, remark="采购")
        owner_device = await login("a", "d")
        await a.ok("set_group_announcement", conversation=g, text="独立公告")
        for client in [b, outsider]:
            for method, args in [
                ("set_group_description", dict(text="拒绝")),
                ("clear_avatar", {}),
                ("begin_avatar_upload", dict(size=len(red))),
            ]:
                assert "error" in await client.ask(method, conversation=g, **args)
        assert "error" in await outsider.ask(
            "get_avatar", conversation=g, revision=0, offset=0
        )
        assert "error" in await a.ask(
            "set_group_description", conversation=g, text="🌏" * 257
        )
        await a.ok("set_group_description", conversation=g, text="🌏" * 256)
        await a.ok("set_group_description", conversation=g, text="群资料验收")
        with tempfile.TemporaryDirectory() as home:
            root = Path(home)
            path = root / "group.png"
            path.write_bytes(png((0, 0, 255), 4))
            gui = Desktop()
            await gui.start(probe, root, f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws",
                            native=screenshots is not None, platform="xcb" if screenshots else None)
            try:
                await gui.wait("filter", lambda r: "研发" in r["names"])
                await gui.call("group", id=g)
                await gui.wait(
                    "group_profile",
                    lambda r: r.get("editable") and "采购" in r["members"] and r.get("descriptionHeadingFirst"),
                )
                await check_announcement(gui, owner_device, g, screenshots)
                if screenshots:
                    return
                await gui.call("group_profile", image=str(path))
                await gui.wait(
                    "group_profile",
                    lambda r: r.get("groupImage") == "#0000ff"
                    and r.get("userImage") == "#ff0000",
                    group=g,
                )
                await gui.call("group_profile", description="第一行\n第二行")
                await gui.wait(
                    "group_profile", lambda r: r.get("description") == "第一行\n第二行"
                )
                for query in ["设计", "采购", "b"]:
                    assert (await gui.call("group_profile", query=query))[
                        "members"
                    ] == ["采购"]
                await gui.call("group_profile", query="项目")
                await b.ok("set_user_profile", nickname="项目经理", signature="")
                await gui.wait("group_profile", lambda r: r["members"] == ["采购"])
                await a.ok("set_friend_remark", user=2, remark="")
                await gui.wait("group_profile", lambda r: r["members"] == ["项目经理"])
                rec = await b.ok("get_avatar", conversation=g, revision=1, offset=0)
                stored = base64.b64decode(rec["data"])
                assert rec["media_type"] == "image/png" and struct.unpack_from(
                    ">2I", stored, 16
                ) == (256, 256)
                assert (await gui.call("member_context", member=2))["openRequested"]
                await gui.wait(
                    "message_menu", lambda menu: "设为管理员" in menu.get("actions", [])
                )
                await a.ok("set_group_admin", conversation=g, user=2, admin=True)
                await gui.wait(
                    "moderate",
                    lambda state: any(
                        row["id"] == 2 and "管理员" in row["accessible"]
                        for row in state.get("list", [])
                    ),
                    members=True,
                )
                await gui.call("message_menu", action="设为管理员")
                await gui.wait("message_menu", lambda menu: not menu.get("open"))
                assert (await gui.call("member_context", member=2))["openRequested"]
                await gui.wait(
                    "message_menu", lambda menu: "取消管理员" in menu.get("actions", [])
                )
                await gui.call("message_menu", action="取消管理员")
                await gui.wait(
                    "moderate",
                    lambda state: any(
                        row["id"] == 2 and "管理员" not in row["accessible"]
                        for row in state.get("list", [])
                    ),
                    members=True,
                )
                print("PASS stale member menu cannot reverse the action named on it", flush=True)
                await a.ok("set_group_admin", conversation=g, user=2, admin=True)
                await b.ok("set_group_description", conversation=g, text="")
                await b.ok(
                    "finish_avatar_upload",
                    upload=await prepare_avatar(b, red, conversation=g),
                )
                await gui.wait(
                    "group_profile", lambda r: r.get("groupImage") == "#ff0000", group=g
                )
                peer = Desktop()
                try:
                    await peer.start(
                        probe,
                        root / "peer",
                        f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws",
                        user="b",
                        user_id=2,
                    )
                    await peer.wait("filter", lambda s: "研发" in s["names"])
                    await peer.call("group", id=g)
                    await peer.wait(
                        "group_profile",
                        lambda s: s.get("editable")
                        and s.get("groupImage") == "#ff0000",
                        group=g,
                    )
                    await peer.stop()
                    await a.ok(
                        "set_group_description", conversation=g, text="离线后更新"
                    )
                    await a.ok("set_group_admin", conversation=g, user=2, admin=False)
                    await peer.start(
                        probe,
                        root / "peer",
                        f"ws://127.0.0.1:{a.ws.remote_address[1]}/ws",
                        user="b",
                        user_id=2,
                    )
                    await peer.wait("filter", lambda s: "研发" in s["names"])
                    await peer.call("group", id=g)
                    await peer.wait(
                        "group_profile",
                        lambda s: s.get("description") == "离线后更新"
                        and not s["editable"]
                        and s.get("groupImage") == "#ff0000",
                        group=g,
                    )
                    await a.ok("set_group_admin", conversation=g, user=2, admin=True)
                    await peer.wait("group_profile", lambda s: s.get("editable"))
                finally:
                    await peer.stop()
                key = await prepare_avatar(b, blue, conversation=g)
                await a.ok("set_group_admin", conversation=g, user=2, admin=False)
                assert "error" in await b.ask("finish_avatar_upload", upload=key)
                await a.ok("clear_avatar", conversation=g)
                await gui.wait(
                    "group_profile",
                    lambda r: "groupImage" not in r and r.get("userImage") == "#ff0000",
                    group=g,
                )
                assert (await gui.call("pin"))["announcement"] == "独立公告"
                await b.ok("leave_group", conversation=g)
                assert "error" in await b.ask(
                    "get_avatar", conversation=g, revision=1, offset=0
                )
                await gui.wait("group_profile", lambda r: r["members"] == [])
            finally:
                await gui.stop()
        print(
            "PASS real Qt image chooser/SDK upload, two cache namespaces, roles/demotion, description and announcement, search, live membership"
        )


if __name__ == "__main__":
    if len(sys.argv) > 2:
        screenshots = Path(sys.argv[2]).resolve()
        screenshots.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="chat-group-x11-") as root:
            sys.exit(run_x11(Path(root), "from group_profiles import main; import asyncio; from pathlib import Path; "
                             "asyncio.run(main(sys.argv[1], Path(sys.argv[2])))", Path(sys.argv[1]).resolve(), screenshots))
    asyncio.run(main(sys.argv[1]))
