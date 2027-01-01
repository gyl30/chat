import asyncio
from contextlib import AsyncExitStack
import json
import os
from pathlib import Path
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import urllib.request

from websockets.asyncio.client import connect
from websockets.asyncio.server import serve

from isolated import Store, begin, chat, login, put


async def until(check, label):
    start = time.monotonic()
    while time.monotonic() - start < 12:
        result = check()
        if asyncio.iscoroutine(result):
            result = await result
        if result:
            return result
        await asyncio.sleep(0.025)
    raise AssertionError(label)


class Gate:
    def __init__(self, upstream):
        self.upstream = upstream
        self.hold = set()
        self.messages = []
        self.held = []
        self.hold_requests = set()
        self.held_requests = []
        self.transform = None

    async def handle(self, downstream):
        async with connect(self.upstream) as server:
            self.down = downstream
            methods = {}

            async def send():
                async for packet in downstream:
                    request = json.loads(packet)
                    methods[request["id"]] = request["method"]
                    self.messages.append(request)
                    if request["method"] in self.hold_requests:
                        self.held_requests.append((server, request))
                    else:
                        await server.send(packet)

            async def receive():
                async for packet in server:
                    result = json.loads(packet)
                    method = methods.pop(result.get("id"), result.get("method"))
                    if self.transform:
                        self.transform(method, result)
                    if method in self.hold:
                        self.held.append((method, result))
                    else:
                        await downstream.send(json.dumps(result) if self.transform else packet)

            tasks = [asyncio.create_task(fn()) for fn in (send, receive)]
            try:
                await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
            finally:
                for task in tasks:
                    task.cancel()
                await asyncio.gather(*tasks, return_exceptions=True)

    async def release(self, method, error=False):
        self.hold.discard(method)
        for key, reply in self.held.copy():
            if key == method:
                self.held.remove((key, reply))
                if error:
                    reply.pop("result", None)
                    reply["error"] = {"code": -32000, "message": "QA search failure"}
                await self.down.send(json.dumps(reply))

    async def release_requests(self, method):
        self.hold_requests.discard(method)
        for server, request in self.held_requests.copy():
            if request["method"] == method:
                self.held_requests.remove((server, request))
                await server.send(json.dumps(request))

    async def caught(self, method):
        await until(lambda: any(k == method for k, _ in self.held), method)


class Desktop:
    def __init__(self):
        self.calls = asyncio.Lock()

    async def start(
        self,
        binary,
        root,
        url,
        user="a",
        user_id=1,
        password="pass",
        *,
        native=False,
        platform=None,
        stderr=None,
    ):
        await self.launch(binary, root, url, native=native, platform=platform, stderr=stderr)
        await self.call("login", user=user, password=password)
        await self.wait("login_state", lambda r: r["user"] == user_id and not r["reconnecting"])

    async def launch(self, binary, root, url, *, native=False, platform=None, stderr=None):
        env = dict(
            os.environ,
            XDG_DATA_HOME=str(root / "data"),
            XDG_CONFIG_HOME=str(root / "config"),
            XDG_CACHE_HOME=str(root / "cache"),
            XDG_STATE_HOME=str(root / "state"),
            QT_SCALE_FACTOR="1",
        )
        if native:
            if platform:
                env["QT_QPA_PLATFORM"] = platform
            else:
                env.pop("QT_QPA_PLATFORM", None)
            env["CHAT_TEST_NATIVE_DESKTOP"] = "1"
        else:
            env["QT_QPA_PLATFORM"] = "offscreen"
            env.pop("CHAT_TEST_NATIVE_DESKTOP", None)
        self.proc = await asyncio.create_subprocess_exec(
            binary, url, env=env, stdin=-1, stdout=-1, stderr=stderr
        )
        if platform:
            actual = (await self.call("desktop_environment"))["platform"]
            if actual != platform and not (
                platform == "wayland" and actual.startswith("wayland-")
            ):
                await self.stop()
                raise RuntimeError(
                    f"Qt platform mismatch: expected {platform}, got {actual}"
                )

    async def call(self, op, **params):
        async with self.calls:
            self.proc.stdin.write((json.dumps(dict(op=op, **params)) + "\n").encode())
            await self.proc.stdin.drain()
            try:
                response = await asyncio.wait_for(self.proc.stdout.readline(), 8)
            except asyncio.TimeoutError as error:
                raise asyncio.TimeoutError(f"Qt probe did not reply to {op}") from error
        if not response:
            raise RuntimeError(f"Qt probe exited before replying to {op}")
        return json.loads(response)

    async def wait(self, op, check, **params):
        async def test():
            result = await self.call(op, **params)
            return result if check(result) else None

        return await until(test, op)

    async def stop(self):
        if self.proc.returncode is None:
            self.proc.kill()
            await self.proc.wait()


async def sidebar_search_cases(ui, gate, reader, sender, conversation):
    buckets = {}
    for size in (4, 5, 6):
        query = f"侧栏{size}条"
        ids = []
        for n in range(size):
            text = f"{query} {n}"
            if size == 6 and n == 0:
                text = "长英文NoBreakToken" * 90 + "\n\n中文 😃\n" * 60 + f"{query} {query}"
            reply = await sender.ok(
                "send_message",
                conversation=conversation,
                text=text,
                client_id=7000 + size * 10 + n,
            )
            ids.append(reply["id"])
        buckets[query] = ids[::-1]

    for query, ids in buckets.items():
        start = len(gate.messages)
        await ui.call("sidebar_search", query=query)
        state = await ui.wait("sidebar_search", lambda r: r["ids"] == ids)
        assert not state["more"] and not state["rooms"], state
        assert sum(
            request["method"] == "search_all_messages"
            for request in gate.messages[start:]
        ) == 1

    query = "侧栏6条"
    state = await ui.call("sidebar_search")
    assert state["query"] == query and state["ids"] == buckets[query], state
    assert state["snips"][-1].count(query) == 2 and "\n" not in state["snips"][-1], state["snips"][-1]

    gate.hold.add("search_all_messages")
    try:
        await ui.call("sidebar_search", query="侧栏4条")
        await gate.caught("search_all_messages")
        state = await ui.call("sidebar_search", query="")
        assert state["rooms"] and not state["ids"] and not state["more"], state
    finally:
        await gate.release("search_all_messages")
    state = await ui.call("sidebar_search")
    assert state["rooms"] and not state["ids"] and not state["more"], state
    gate.hold.add("search_all_messages")
    query = "侧栏空状态验收"
    try:
        loading = await ui.call("sidebar_search", query=query)
        assert loading["status"] == "正在搜索…" and not loading["rows"], loading
        await gate.caught("search_all_messages")
        assert (await ui.call("sidebar_search"))["status"] == "正在搜索…"
    finally:
        await gate.release("search_all_messages")
    empty = await ui.wait("sidebar_search", lambda r: r["status"] == "未找到相关结果")
    assert not empty["rows"] and not empty["more"], empty
    await reader.ok("set_friend_remark", user=2, remark=query)
    matched = await ui.wait("sidebar_search", lambda r: r["rows"] == 2)
    assert not matched["status"] and not matched["ids"] and not matched["more"], matched
    await reader.ok("set_friend_remark", user=2, remark="")
    await ui.wait("sidebar_search", lambda r: r["status"] == "未找到相关结果")
    await ui.call("sidebar_search", query="")
    print("PASS sidebar loading, real empty state and live friend refresh remain outside the result model")
    print("PASS sidebar lists every hit newest first, automatic search and late-response isolation")

    await ui.call("sidebar_search", query="侧栏4条")
    await ui.wait("sidebar_search", lambda r: r["ids"] == buckets["侧栏4条"])
    await ui.call("sidebar_search", key="down")
    await ui.wait("sidebar_search", lambda r: r["resultsFocused"])
    start = len(gate.messages)
    await ui.call("sidebar_search", key="enter")
    first = buckets["侧栏4条"][0]
    await until(
        lambda: any(
            m["method"] == "get_messages" and first in m["params"].values()
            for m in gate.messages[start:]
        ),
        "Enter opens the first sidebar hit in context",
    )
    await ui.call("sidebar_search", query="侧栏4条")
    await ui.wait("sidebar_search", lambda r: r["ids"] == buckets["侧栏4条"])
    await ui.call("sidebar_search", key="escape")
    await ui.wait("sidebar_search", lambda r: r["rooms"] and r["query"] == "")
    print("PASS sidebar search keyboard: Down focuses results, Enter opens the first hit, Escape returns to chats")

    await ui.call("sidebar_search", query="侧栏6条")
    await ui.wait("sidebar_search", lambda state: state["ids"] == buckets["侧栏6条"])
    gate.hold.add("resume_session")
    start = len(gate.messages)
    await gate.down.close()
    offline = await ui.wait(
        "sidebar_search",
        lambda state: state["status"] == "连接已断开，暂时无法搜索聊天记录",
    )
    assert offline["query"] == "侧栏6条" and not offline["ids"] and not offline["more"], offline
    await reader.ok("set_friend_remark", user=2, remark="侧栏4条")
    changed = await ui.call("sidebar_search", query="侧栏4条")
    assert changed["status"] == offline["status"] and not changed["ids"], changed
    await gate.caught("resume_session")
    assert not any(request["method"] == "search_all_messages" for request in gate.messages[start:])
    await gate.release("resume_session")
    await ui.wait("sidebar_search", lambda state: state["ids"] == buckets["侧栏4条"])
    searches = [
        request["params"]["query"] for request in gate.messages[start:]
        if request["method"] == "search_all_messages"
    ]
    assert searches == ["侧栏4条"], searches
    await ui.call("sidebar_search", query="")
    await reader.ok("set_friend_remark", user=2, remark="")
    print("PASS sidebar keeps the query offline, drops remote rows and searches the current text after authentication")


async def search_cases(ui, gate, a, b, g):
    await sidebar_search_cases(ui, gate, a, b, g)
    ids = []
    for n in range(102):
        ids.append((await b.ok("send_message", conversation=g, text=f"事务回归 {n}", client_id=100 + n))["id"])

    async def rows(count, **params):
        return await ui.wait("searchui", lambda r: len(r.get("ids", [])) == count, **params)

    unrelated = (await b.ok("create_group", title="跨设备清空", members=[1]))["conversation"]
    source = (await b.ok("send_message", conversation=unrelated, text="引用源", client_id=3100))["id"]
    anchor = (await a.ok("send_message", conversation=unrelated, text="上下文定位", client_id=3101, reply_to=source))["id"]
    peer = (await b.ok("send_message", conversation=unrelated, text="邻近初稿", client_id=3102))["id"]
    await ui.call("searchui", open=True)
    await ui.call("searchui", query="上下文定位")
    await rows(1)
    gate.messages.clear()
    await ui.call("searchui", row=0, enter=True)
    await until(
        lambda: any(m["method"] == "get_messages" and m["params"].get("around") == anchor for m in gate.messages),
        "anchored chat page",
    )
    await ui.wait("state", lambda r: r["conv"] == unrelated and {source, anchor, peer} <= {m["id"] for m in r["rows"]})
    kept = await ui.call("searchui")
    assert kept["open"] and kept["ids"] == [anchor] and kept["query"] == "上下文定位", kept
    print("PASS sidebar search result opens the chat around the anchor and keeps the results", flush=True)

    await ui.call("searchui", query="事务回归")
    first = await rows(50)
    assert first["more"] and first["ids"] == ids[:-51:-1], first
    await ui.call("searchui", more=True)
    await rows(100)
    await ui.call("searchui", row=50)
    position = (await ui.call("searchui"))["scroll"]
    assert position > 0
    await b.ok("delete_message", conversation=g, message=ids[2])
    assert (await rows(99))["scroll"] == position
    await ui.call("searchui", more=True)
    await rows(101)
    assert [
        r["params"]["before"]
        for r in gate.messages
        if r["method"] == "search_all_messages" and "before" in r["params"]
    ][-1] == ids[2]
    for revoke in (False, True):
        await ui.call("searchui", query="事务回归 101" if revoke else "事务回归 100")
        state = await rows(1)
        params = dict(conversation=g, message=state["ids"][0])
        if revoke:
            await b.ok("delete_message", **params)
        else:
            await b.ok("edit_message", **params, text="改后正文")
        state = await ui.wait("searchui", lambda r: r["status"] == "未找到相关结果")
        assert not state["ids"], state
    await ui.call("searchui", query="事务回归")
    first = await rows(50)
    gate.hold.add("search_all_messages")
    await ui.call("searchui", more=True)
    await gate.caught("search_all_messages")
    await gate.release("search_all_messages", error=True)
    failed = await ui.wait("searchui", lambda r: "QA search failure" in r["status"])
    assert failed["more"] and failed["ids"] == first["ids"], failed
    await ui.call("searchui", more=True)
    await rows(99)
    print("PASS sidebar search pages, live edit/withdrawal removal, error and retry keep loaded rows", flush=True)

    await ui.wait("select", lambda r: r["ok"], conv=g)
    await ui.call("searchui", close=True)
    await ui.call("searchui", open=True, inConversation=True)
    scoped = await ui.wait("searchui", lambda r: r["scope"] == g)
    assert scoped["open"] and "跨设备清空" not in scoped["scopeLabel"] and scoped["scopeLabel"], scoped
    assert scoped["status"] == "输入关键词搜索这个会话的消息", scoped
    await ui.call("searchui", query="上下文定位")
    await ui.wait("searchui", lambda r: r["status"] == "未找到相关结果")
    await ui.call("searchui", query="事务回归 9")
    scoped = await ui.wait("searchui", lambda r: len(r["ids"]) == 11)
    assert scoped["ids"] == sorted(scoped["ids"], reverse=True), scoped
    gate.messages.clear()
    await ui.call("searchui", key="f3")
    await ui.wait("searchui", lambda r: r["selected"] == scoped["ids"][0])
    await ui.call("searchui", key="f3")
    await ui.wait("searchui", lambda r: r["selected"] == scoped["ids"][1])
    await ui.wait("state", lambda r: r["conv"] == g and scoped["ids"][1] in {m["id"] for m in r["rows"]})
    await ui.call("searchui", key="shift+f3")
    await ui.wait("searchui", lambda r: r["selected"] == scoped["ids"][0])
    await ui.call("searchui", key="escape")
    cleared = await ui.wait("searchui", lambda r: r["query"] == "")
    assert cleared["open"] and cleared["scope"] == g, cleared
    await ui.call("searchui", key="escape")
    await ui.wait("searchui", lambda r: not r["open"] and not r["scope"])
    print("PASS in-chat search lives in the sidebar: scoped hits, F3/Shift+F3 jump, Escape clears then leaves", flush=True)

    await ui.call("searchui", open=True, inConversation=True)
    await ui.call("searchui", query="事务回归")
    await rows(50)
    await b.ok("remove_group_member", conversation=g, user=1)
    await ui.wait("searchui", lambda r: not r["scope"] and not r["ids"])
    await ui.call("searchui", close=True)
    print("PASS losing the searched conversation leaves the in-chat search", flush=True)


async def pin_cases(ui, gate, a, b, g):
    await b.ok("set_group_announcement", conversation=g, text="独立公告")
    old = (await b.ok("send_message", conversation=g, text="旧置顶正文", client_id=11))["id"]
    await b.ok("pin_group_message", conversation=g, message=old)
    await ui.call("group", id=g)
    await ui.wait("pin", lambda r: "旧置顶正文" in r.get("pin", ""))
    gate.hold.add("sync")
    latest = (await b.ok("send_message", conversation=g, text="更新列表", client_id=12))["id"]
    await b.ok("edit_message", conversation=g, message=latest, text="修改列表")
    await gate.caught("sync")
    await a.ok("clear_history", conversation=g, through=old)
    state = await ui.wait("pin", lambda r: r.get("pin") == "暂无置顶消息")
    assert state["announcement"] == "独立公告"
    await gate.release("sync")
    assert (await ui.call("pin"))["pin"] == "暂无置顶消息"
    newer = (await b.ok("send_message", conversation=g, text="新置顶正文", client_id=13))["id"]
    await b.ok("pin_group_message", conversation=g, message=newer)
    await ui.wait("pin", lambda r: "新置顶正文" in r.get("pin", ""))
    gate.hold.add("sync")
    await a.ok("clear_history", conversation=g, through=newer)
    await ui.wait("pin", lambda r: r.get("pin") == "暂无置顶消息")
    await gate.caught("sync")
    await gate.release("sync", error=True)
    await gate.down.close()
    state = await ui.wait("pin", lambda r: "断开" in r.get("error", ""))
    assert state["pin"] == "暂无置顶消息" and state["announcement"] == "独立公告"
    print("PASS Qt open group overview: equal boundary, delayed/failed list, later pin, disconnect", flush=True)


async def other_views(ui, gate, a, b, g, d):
    import base64

    png = base64.b64decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"
    )
    p = await begin(a, g, 951, png, "inspect.png", "image/png")
    await a.ok("confirm_attachment", upload=951, number=1, etag=put(p["url"], png))
    image = await a.ok("finish_attachment", upload=951)
    await ui.call("preview", conv=g, id=image["id"])
    await ui.wait("dialogstate", lambda r: r.get("image"))
    await ui.call("dialogstate", save=True)
    await ui.wait("dialogstate", lambda r: r.get("chooser"))
    await a.ok("clear_history", conversation=g, through=image["id"])
    await ui.wait("dialogstate", lambda r: not r["shown"])
    assert "url" in await b.ok("get_attachment", conversation=g, message=image["id"])
    denied = await a.ask("get_attachment", conversation=g, message=image["id"])
    assert denied.get("error", {}).get("code") == -32007
    late = await begin(a, g, 952, png, "late.png", "image/png")
    await a.ok("confirm_attachment", upload=952, number=1, etag=put(late["url"], png))
    late = (await a.ok("finish_attachment", upload=952))["id"]
    gate.hold.add("get_attachment")
    await ui.call("preview", conv=g, id=late)
    await gate.caught("get_attachment")
    await a.ok("clear_history", conversation=g, through=late)
    await ui.wait("dialogstate", lambda r: not r["shown"])
    await gate.release("get_attachment")
    assert not (await ui.call("dialogstate"))["shown"]
    await ui.wait("select", lambda r: r["ok"], conv=d)
    await ui.call("draft", text="保留草稿")
    old = (await b.ok("send_message", conversation=d, text="截止", client_id=210))["id"]
    await ui.wait("state", lambda r: any(m["id"] == old for m in r["rows"]))
    gate.hold.update({"clear_history", "conversation_view"})
    await ui.call("clear", conv=d)
    await ui.wait("confirm", lambda r: r["open"])
    await gate.caught("clear_history")
    newer = (await b.ok("send_message", conversation=d, text="保留", client_id=211))["id"]
    gate.held.clear()
    gate.hold.clear()
    await ui.call("clear", conv=d)
    await until(lambda: len([r for r in gate.messages if r["method"] == "clear_history"]) == 2, "clear retry")
    assert [r["params"]["through"] for r in gate.messages if r["method"] == "clear_history"] == [old, old]
    st = await ui.wait("state", lambda r: r["floor"] >= old and any(m["id"] == newer for m in r["rows"]))
    assert st["draft"] == "保留草稿" and all(m["id"] > old for m in st["rows"])
    print("PASS Qt image/save invalidation, independent references and draft after fixed-H retry", flush=True)


async def outbox(ui, gate, a, b, d, root, db, binary, url):
    await ui.wait("select", lambda r: r["ok"], conv=d)
    await ui.wait("state", lambda r: r["enabled"])
    gate.hold.add("send_message")
    text = "确认丢失"
    await ui.call("send", text=text)
    await gate.caught("send_message")
    (journal,) = list((root / "data").rglob("tasks.sqlite3"))

    def out():
        with sqlite3.connect(journal) as c:
            return c.execute("select client from text_outbox where body=?", (text,)).fetchall()

    ((client_id,),) = out()
    await ui.stop()
    with sqlite3.connect(db) as c:
        (mid,) = c.execute("select id from messages where sender_id=1 and client_id=?", (client_id,)).fetchone()
    await a.ok("clear_history", conversation=d, through=mid)
    gate.held.clear()
    gate.hold.clear()
    await ui.start(binary, root, url)
    await until(lambda: not out(), "hidden ACK retires outbox")
    await ui.wait("select", lambda r: r["ok"], conv=d)
    assert all(m["text"] != text for m in (await ui.call("state"))["rows"])
    assert [m["id"] for m in (await b.ok("search_all_messages", query=text))["messages"]] == [mid]
    print("PASS real Qt process death, hidden receipt reconciliation with original client_id", flush=True)


async def outbox_queue(ui, gate, direct, group, root, db, binary, entry):
    await ui.stop()
    (journal,) = (root / "data").rglob("tasks.sqlite3")
    first = list(range(8101, 8113))
    second = list(range(8201, 8207))
    rejected = 8100
    with sqlite3.connect(journal) as conn:
        conn.executemany(
            "INSERT INTO text_outbox(user,client,conversation,body,created,rejection) VALUES(?,?,?,?,unixepoch(),?)",
            [(1, rejected, direct, "已拒绝", -32015)]
            + [(1, client, direct, f"队列 {client}", 0) for client in first]
            + [(1, client, group, f"队列 {client}", 0) for client in second],
        )
    start = len(gate.messages)
    method = "send_message"
    gate.hold.add(method)
    await ui.start(binary, root, entry)

    def sent(conversation):
        return [
            r["params"]["client_id"]
            for r in gate.messages[start:]
            if r["method"] == method and r["params"]["conversation"] == conversation
        ]

    await until(lambda: len(gate.held) == 2, "only the two independent Outbox heads")
    assert sent(direct) == first[:1] and sent(group) == second[:1]
    await gate.release(method)

    def remaining():
        with sqlite3.connect(journal) as conn:
            return conn.execute("SELECT client FROM text_outbox WHERE user=1").fetchall()

    await until(lambda: remaining() == [(rejected,)], "queued messages acknowledged, rejection retained")
    assert sent(direct) == first and sent(group) == second
    with sqlite3.connect(db) as conn:
        for conversation, expected in ((direct, first), (group, second)):
            assert [
                client for (client,) in conn.execute(
                    "SELECT client_id FROM messages WHERE conversation_id=? AND sender_id=1 "
                    "AND client_id BETWEEN 8100 AND 8206 ORDER BY id", (conversation,)
                )
            ] == expected
    print("PASS Outbox dispatches independent heads, preserves 18 row order and skips definitive rejection", flush=True)


async def file_search(ui, gate, b):
    group = (await b.ok("create_group", title="共享文件搜索", members=[1]))["conversation"]
    names = ["Résumé%_文件.TXT", "Réglage.zip"]

    async def publish(client, filename):
        data = filename.encode()
        part = await begin(b, group, client, data, filename)
        await b.ok("confirm_attachment", upload=client, number=1, etag=put(part["url"], data))
        return (await b.ok("finish_attachment", upload=client))["id"]

    first_id, second_id = [await publish(client, name) for client, name in enumerate(names, 9001)]
    await ui.wait("select", lambda r: r["ok"], conv=group)
    await ui.call("searchui", open=True, inConversation=True)
    await ui.wait("searchui", lambda r: r.get("open"), inConversation=True)
    await ui.call("searchui", inConversation=True, query="RÉSUMÉ%_")
    await ui.wait("searchui", lambda r: r.get("ids") == [first_id], inConversation=True)
    await ui.call("searchui", inConversation=True, query="RÉ")
    await ui.wait("searchui", lambda r: r.get("ids") == [second_id, first_id], inConversation=True)
    await ui.call("searchui", inConversation=True, close=True)

    method = "get_messages"
    await ui.call("history", open=True, conv=group, category=2)
    await ui.wait("history", lambda r: [v["id"] for v in r["rows"]] == [second_id, first_id])
    gate.hold.add(method)
    await ui.call("history", tab=1)
    await gate.caught(method)
    await gate.release(method, error=True)
    await ui.wait("history", lambda r: r.get("statusVisible") and "QA search failure" in r.get("status", ""))
    await ui.call("history", tab=3)
    await ui.wait("history", lambda r: r.get("widgetRows") == 0 and r["empty"] == "暂无链接" and not r["more"])
    await ui.call("history", tab=1)
    await ui.wait("history", lambda r: r.get("widgetRows") == 0 and r["empty"] == "暂无图片" and not r["statusVisible"])

    pages = [await publish(client, f"分页{index}.txt") for index, client in enumerate(range(9100, 9151))]
    await ui.call("history", tab=2)
    first = (await ui.wait("history", lambda r: r.get("count") == 50 and r["more"]))["rows"]
    assert [v["id"] for v in first] == pages[:0:-1]
    await ui.call("history", more=True)
    rows = (await ui.wait("history", lambda r: r.get("count") == 53 and not r["more"]))["rows"]
    assert [v["id"] for v in rows] == pages[::-1] + [second_id, first_id]
    assert (await b.ok("remove_group_member", conversation=group, user=1))["changed"]
    await ui.wait("state", lambda r: r["conv"] != group)
    await ui.wait("history", lambda r: not r["open"])
    print("PASS shared files: Unicode filename search, tab errors, empty tabs, 50/53 pages and membership loss", flush=True)


async def capture_cases(ui, b):
    group = (await b.ok("create_group", title="截图发送", members=[1]))["conversation"]
    other = (await b.ok("create_group", title="图片草稿", members=[1]))["conversation"]
    await ui.wait("select", lambda r: r["ok"], conv=group)

    async def images(conversation=group):
        page = await b.ok("get_messages", conversation=conversation)
        return [m for m in page["messages"] if m.get("attachment")]

    async def texts(conversation=group):
        page = await b.ok("get_messages", conversation=conversation)
        return [m["text"] for m in page["messages"] if not m.get("attachment") and m["content"] == "message"]

    await ui.call("capture", start=True)
    ratio = (await ui.wait("capture", lambda r: r.get("open")))["ratio"]
    await ui.call("capture", drag=[100, 100, 299, 199])
    await ui.call("capture", tool="captureRectangle", drag=[120, 120, 200, 180])
    assert (await ui.call("capture"))["annotations"] == 1
    await ui.call("capture", key="return")
    await ui.wait("capture", lambda r: not r["exists"])
    pending = await ui.call("compose_images")
    assert pending["count"] == 1 and pending["visible"] and pending["send"], pending
    assert not await images()
    await ui.call("draft", text="截图说明")
    await ui.call("send")
    (message,) = await until(images, "screenshot message")
    assert message["attachment"]["media_type"] == "image/png", message
    assert message["caption"] == "截图说明", message
    auth = await b.ok("get_attachment", conversation=group, message=message["id"])
    with urllib.request.urlopen(auth["url"]) as response:
        data = response.read()
    assert struct.unpack(">II", data[16:24]) == (round(200 * ratio), round(100 * ratio))
    cleared = await ui.wait("compose_images", lambda r: r["count"] == 0)
    assert not cleared["visible"] and cleared["text"] == "" and not cleared["send"], cleared
    assert not await texts()

    await ui.call("capture", start=True)
    await ui.wait("capture", lambda r: r.get("open"))
    await ui.call("capture", key="escape")
    await ui.wait("capture", lambda r: not r["exists"])
    assert (await ui.call("compose_images"))["count"] == 0
    print("PASS screenshot: the annotated selection waits in the composer and is sent with its caption, Escape cancels", flush=True)

    await ui.call("compose_images", paste=[40, 30])
    await ui.call("compose_images", paste=[50, 20])
    assert (await ui.call("compose_images", paste=[60, 10]))["count"] == 3
    assert (await ui.call("compose_images", remove=1))["count"] == 2
    await ui.call("draft", text="未发送的说明")
    await ui.wait("select", lambda r: r["ok"], conv=other)
    assert (await ui.call("compose_images"))["count"] == 0
    await ui.wait("select", lambda r: r["ok"], conv=group)
    kept = await ui.call("compose_images")
    assert kept["count"] == 2 and kept["text"] == "未发送的说明", kept
    await ui.call("send")
    sent = await until(lambda: images_after(images, 3), "two pasted images")
    sizes = []
    for item in sent[1:]:
        auth = await b.ok("get_attachment", conversation=group, message=item["id"])
        with urllib.request.urlopen(auth["url"]) as response:
            sizes.append(struct.unpack(">II", response.read()[16:24]))
    assert sizes == [(40, 30), (60, 10)], sizes
    assert [m["caption"] for m in sent[1:]] == [None, "未发送的说明"], sent
    await ui.wait("compose_images", lambda r: r["count"] == 0 and r["text"] == "")

    await ui.call("compose_images", paste=[20, 20])
    await ui.call("draft", text="**粗体**", markdown=True)
    await ui.call("send")
    sent = await until(lambda: images_after(images, 4), "markdown image")
    assert sent[-1]["caption"] is None, sent[-1]
    assert await until(texts, "markdown text") == ["**粗体**"]
    await ui.call("draft", text="", markdown=False)
    print("PASS pasted images: removable thumbnails per conversation, caption on the last image, Markdown text sent separately", flush=True)

    await ui.call("capture", start=True)
    await ui.wait("capture", lambda r: r.get("open"))
    await ui.call("capture", drag=[50, 50, 129, 89])
    assert (await b.ok("remove_group_member", conversation=group, user=1))["changed"]
    await ui.wait("state", lambda r: r["conv"] != group)
    await ui.call("capture", key="return")
    copied = [round(80 * ratio), round(40 * ratio)]
    await ui.wait("capture", lambda r: not r["exists"] and r["clipboard"] == copied)
    await ui.wait("state", lambda r: "截图已复制到剪贴板" in r.get("notice", ""))
    assert (await ui.call("compose_images"))["count"] == 0
    print("PASS screenshot: a lost conversation keeps it on the clipboard", flush=True)


async def images_after(images, count):
    found = await images()
    return found if len(found) >= count else None


async def transfer_order(ui, gate, reader, group, direct, root):
    async def send(room, name):
        path = root / name
        path.write_bytes(name.encode())
        await ui.call("upload", conv=room, path=str(path))

    async def files(room):
        rows = (await reader.ok("get_messages", conversation=room))["messages"]
        return [msg["attachment"]["filename"] for msg in rows if msg.get("attachment")]

    for i, action in enumerate(("取消上传", "暂停上传")):
        first, second, other = [f"{i}-{name}.bin" for name in ("first", "second", "other")]
        gate.hold.add("begin_attachment")
        await send(group, first)
        await gate.caught("begin_attachment")
        gate.hold.discard("begin_attachment")
        await send(group, second)
        await send(direct, other)

        async def crossed():
            return other in await files(direct)

        async def advanced():
            return second in await files(group)

        await until(crossed, "另一会话的附件被阻塞")
        assert second not in await files(group), "同一会话的附件越序送达"
        tasks = await ui.call("transfers")
        label = next(x for x in tasks["labels"] if first in x)
        assert (await ui.call("transfers", label=label, action=action)).get("triggered"), tasks
        await until(advanced, f"{action}后第二个附件仍被阻塞")
        await gate.release("begin_attachment")
        assert first not in await files(group)
        print(f"PASS {action}前同会话保序，其他会话不受影响，操作后第二个附件送达", flush=True)


async def transfers(ui, gate, a, b, g, d, root, db, binary, entry, server):
    async with AsyncExitStack() as stack:
        c = await login(stack, server, "c", "c", True)
        await a.ok("send_friend_request", user=3)
        await c.ok("respond_friend_request", user=1, accept=True)
        second = (await a.ok("open_direct_conversation", user=3))["conversation"]
        await c.ok("send_message", conversation=second, text="新会话", client_id=333)
        await a.ok("set_friend_remark", user=2, remark="备注乙")
        await ui.wait("select", lambda r: r["ok"], conv=second)
        await ui.wait("select", lambda r: r["ok"], conv=d)
        part_size = 16 * 1024 * 1024
        sources = {}
        for target, size in ((d, part_size + 1), (second, part_size - 1), (g, part_size)):
            folder = root / str(target)
            folder.mkdir()
            source = folder / "同名.bin"
            source.write_bytes(b"x" * size)
            sources[target] = source
        path = sources[d]
        gate.hold.add("confirm_attachment")
        for target, source in sources.items():
            await ui.call("upload", conv=target, path=str(source))

        def tasks():
            with sqlite3.connect(db) as conn:
                return dict(conn.execute("select conversation,client_id from attachment_uploads"))

        await until(lambda: len(tasks()) == 3, "three distinct uploads")
        ids = tasks()
        assert len(set(ids.values())) == 3

        def first_parts():
            with sqlite3.connect(db) as conn:
                return set(conn.execute(
                    "SELECT u.client_id,p.number FROM attachment_uploads u JOIN attachment_parts p ON p.upload=u.id WHERE p.etag<>''"
                ))

        await until(lambda: first_parts() == {(cid, 1) for cid in ids.values()}, "each transfer has exactly one confirmed part")
        painted = await ui.call("transfers")
        assert painted["confirmed"] == [0, 0, 0], painted

        async def label(prefix, *, ready=False):
            field = "resumable" if ready else "labels"
            state = await ui.wait("transfers", lambda r: any(x.startswith(prefix + " · ") for x in r[field]))
            return next(x for x in state[field] if x.startswith(prefix + " · "))

        async def action(prefix, name):
            row = await label(prefix, ready=name == "继续上传")
            assert path.name in row
            assert (await ui.call("transfers", label=row, action=name)).get("triggered")

        def paused():
            with sqlite3.connect(db) as conn:
                return {c for (c,) in conn.execute("select conversation from attachment_uploads where state='paused'")}

        expected = set()
        for target, prefix in ((d, "备注乙"), (second, "c"), (g, "资料")):
            await action(prefix, "暂停上传")
            expected.add(target)
            await until(lambda: paused() == expected, "only selected task paused")
        assert paused() == set(ids)
        await a.ok("hide_conversation", conversation=second)
        await a.ok("hide_conversation", conversation=g)
        await label(f"会话 #{second}")
        await ui.call("quit")
        assert await asyncio.wait_for(ui.proc.wait(), 8) == 0
        gate.hold.clear()
        gate.held.clear()
        await ui.start(binary, root, entry)
        await action(f"会话 #{second}", "继续上传")
        await until(lambda: tasks() == {d: ids[d], g: ids[g]}, "resume only hidden direct")
        await action(f"会话 #{g}", "继续上传")
        await until(lambda: tasks() == {d: ids[d]}, "resume only hidden group attachment")
        await action("备注乙", "继续上传")
        await until(lambda: not tasks(), "finish visible direct")
        resumed = [rpc["params"]["upload"] for rpc in gate.messages if rpc["method"] == "resume_attachment"]
        assert resumed == [ids[second], ids[g], ids[d]]
        with sqlite3.connect(db) as conn:
            assert conn.execute(
                "SELECT conversation_id,count(*) FROM messages WHERE sender_id=1 AND client_id=? GROUP BY conversation_id",
                (ids[second],),
            ).fetchall() == [(second, 1)]
        files = (await a.ok("get_messages", conversation=g, category="files"))["messages"]
        assert [f["client_id"] for f in files if f["attachment"]["filename"] == path.name] == [ids[g]]
        with sqlite3.connect(db) as conn:
            (message,) = conn.execute(
                "SELECT m.id FROM messages m JOIN message_attachments a ON a.message_id=m.id "
                "WHERE m.conversation_id=? AND m.client_id=?", (d, ids[d])
            ).fetchone()
        target = root / "downloaded.bin"
        await ui.call("preview", conv=d, id=message, filename=path.name, inline=False)
        await ui.wait("dialogstate", lambda r: r["shown"])
        await ui.call("dialogstate", save=True, destination=str(target))
        await until(target.exists, "SDK downloaded the attachment")
        assert target.read_bytes() == path.read_bytes()
        await ui.call("dialogstate", close=True)
        assert path.exists()
        print(
            "PASS same-name group and direct attachments at 16 MiB +/- 1 byte, hidden destinations, same-device restart and SDK download",
            flush=True,
        )


async def notifications(ui, gate, a, b, group, root):
    def lines():
        return (root / "notifications").read_text().splitlines() if (root / "notifications").exists() else []

    await ui.wait("filter", lambda s: "资料" in s["names"])
    gate.hold.add("sync")

    async def level(n, expires=0):
        count = (await ui.call("deliveries")).get("preference", 0)
        await a.ok("set_notification_level", conversation=group, level=n, until=expires)
        await ui.wait("deliveries", lambda r: r.get("preference", 0) > count)

    expected = []
    for lvl in (2, 1, 0):
        await level(lvl)
        for kind in ("普通", "@a", "全员"):
            text = f"{kind} 通知探针 {lvl}"
            await b.ok("send_message", conversation=group, text=text, client_id=501+lvl*3+("普通","@a","全员").index(kind), mention_all=kind=="全员")
            if lvl==0 or (lvl==1 and kind!="普通"):
                expected.append(text)
    await gate.release("sync")
    await until(lambda: expected[-1] in lines(), "notification matrix")
    assert [x for x in lines() if "通知探针" in x] == expected
    gate.hold.add("sync")
    expires = int(time.time() * 1000) + 2000
    await level(2, expires)
    count = (await ui.call("deliveries")).get("new", 0)
    await b.ok("send_message", conversation=group, text="临时免打扰内", client_id=701, mention_all=True)
    await ui.wait("deliveries", lambda r: r.get("new", 0) > count)
    assert int(time.time() * 1000) < expires
    await until(lambda: int(time.time() * 1000) >= expires, "mute deadline")
    await b.ok("send_message", conversation=group, text="临时免打扰到期", client_id=702, mention_all=True)
    await until(lambda: "临时免打扰到期" in lines(), "expired mute allows new notification")
    assert "临时免打扰内" not in lines()
    await level(0)
    await gate.release("sync")
    print("PASS Qt notification events with a delayed list snapshot", flush=True)


async def contacts_cases(ui, stack, url, a, binary, root):
    await ui.call("drawer", open=True)
    drawer = await ui.wait("drawer", lambda r: r["open"] and r["visible"] and r["name"] == "a")
    assert drawer["coversChat"] and drawer["coversList"], drawer
    trail = (await ui.call("drawer", tabs=8))["tabs"]
    assert "outside" not in trail and "drawerNightMode" in trail and "drawerAccount" in trail, trail
    await ui.call("drawer", escape=True)
    await ui.wait("drawer", lambda r: not r["open"] and not r["visible"])
    await ui.call("drawer", open=True)
    await ui.wait("drawer", lambda r: r["visible"])
    await ui.call("drawer", tapOutside=True)
    await ui.wait("drawer", lambda r: not r["open"] and not r["visible"])
    await ui.call("drawer", open=True)
    toggled = await ui.call("drawer", night=True)
    assert toggled["night"] == toggled["dark"] != drawer["dark"], toggled
    restored = await ui.call("drawer", night=True)
    assert restored["dark"] == drawer["dark"], restored
    await ui.call("drawer", choose="drawerContacts")
    await ui.wait("drawer", lambda r: not r["visible"] and r["contactsDialog"])
    await ui.call("contacts", close=True)
    await ui.call("contacts", open=True)
    await ui.wait("contacts", lambda r: r["names"] == ["b"])
    assert not (await ui.call("contacts"))["requestsEntry"], "empty requests entry"
    await a.ok("create_friend_group", name="同事")
    await a.ok("move_friend", user=2, group="同事")
    await a.ok("set_friend_remark", user=2, remark="小北")
    await ui.wait("contacts", lambda r: r["names"] == ["小北"])
    await ui.wait("contacts", lambda r: r["groups"] == {"同事": 1})
    assert not (await ui.call("contacts", toggle="同事"))["names"]
    await ui.call("contacts", close=True)
    assert not (await ui.call("contacts", open=True))["names"]
    matches = await ui.call("contacts", filter="小北")
    assert matches["names"] == ["小北"] and matches["groups"] == {"同事": 1}
    assert (await ui.call("contacts", filter="b"))["names"] == ["小北"]
    assert not (await ui.call("contacts", filter="无匹配"))["names"]
    restored = await ui.call("contacts", filter="")
    assert not restored["names"] and restored["groups"] == {"同事": 1}
    await a.ok("rename_friend_group", group="同事", name="工作")
    await ui.wait("contacts", lambda r: r["groups"] == {"工作": 1} and r["names"] == ["小北"])
    await ui.call("contacts", profile=True)
    await ui.wait("contacts", lambda r: r.get("profile") == "b" and r["friend"])
    await ui.call("contacts", closeProfile=True)
    await a.ok("delete_friend_group", group="工作")
    await ui.wait("contacts", lambda r: not r["groups"] and r["names"] == ["小北"])
    await ui.call("contacts", filter="小北")
    assert (await ui.call("contacts", searchKey="down"))["focus"] == "userList"
    await ui.call("contacts", searchKey="enter")
    await ui.wait("contacts", lambda r: not r["dialog"] and r["activePeer"] == 2)
    await ui.call("contacts", open=True)
    await ui.call("contacts", menuOn="小北", menu="发消息")
    await ui.wait("contacts", lambda r: not r["dialog"] and r["activePeer"] == 2)
    await ui.call("contacts", open=True)

    c = await login(stack, url, "c", "c", True)
    await c.ok("send_friend_request", user=1)
    await ui.wait("contacts", lambda r: r["requests"] == 1 and r["requestsEntry"] == 1 and r["requestBanner"])
    await ui.call("contacts", requests=True)
    await ui.wait("contacts", lambda r: r.get("profile") == "c" and not r["friend"])
    await ui.call("contacts", reject=True)
    await ui.wait("contacts", lambda r: r["requests"] == 0 and not r["requestsEntry"] and not r["requestBanner"])
    await ui.wait("windows", lambda r: "profileDialog" not in r["visible"])
    assert (await ui.call("contacts"))["names"] == ["小北"]
    await ui.call("add_contact", open=True)
    initial = await ui.wait("add_contact", lambda r: r["open"])
    typed = await ui.call("add_contact", text="c")
    await asyncio.sleep(0.8)
    typed = await ui.call("add_contact")
    assert not typed["results"] and typed["intro"] == initial["intro"], typed
    await ui.call("add_contact", enter=True)
    found = await ui.wait("add_contact", lambda r: r["results"] >= 1)
    assert found["height"] == initial["height"], (initial, found)
    assert initial["height"] == max(360, min(720, initial["windowHeight"] * 4 // 5)), initial
    same = await ui.call("add_contact", text="c ", enter=True)
    assert same["results"] == found["results"] and same["height"] == initial["height"], same
    await ui.call("add_contact", text="无此用户", enter=True)
    missing = await ui.wait("add_contact", lambda r: r["intro"].startswith("没有找到"))
    assert missing["height"] == initial["height"] and not missing["results"], missing
    await ui.call("add_contact", close=True)
    await ui.call("contacts", profileUser=3, name="c")
    await ui.wait("contacts", lambda r: r.get("profile") == "c" and not r["friend"])
    await ui.call("contacts", addFriend=True)
    await ui.wait("windows", lambda r: "profileDialog" not in r["visible"])
    assert "error" in await a.ask("cancel_friend_request", user=3)
    assert not (await a.ok("remove_contact", user=3))["removed"]
    await ui.wait("contacts", lambda r: not r["requests"] and not r["requestsEntry"])
    await c.ok("respond_friend_request", user=1, accept=True)
    await ui.call("contacts", open=True)
    await ui.wait("contacts", lambda r: "c" in r["names"])
    await ui.call("contacts", menuOn="c", menu="删除好友")
    await ui.wait("confirm", lambda r: r["open"], accept=False)
    await ui.call("confirm", accept=True)
    await ui.wait("contacts", lambda r: r["names"] == ["小北"])
    await ui.call("contacts", close=True)
    await a.ok("set_friend_remark", user=2, remark="")
    await login(stack, url, "fresh", "e", True)
    fresh = Desktop()
    stack.push_async_callback(fresh.stop)
    await fresh.start(binary, root / "fresh", url, user="fresh", user_id=4)
    await fresh.wait("filter", lambda r: r["emptyActions"] and not r["names"])
    await fresh.call("filter", emptyAddFriend=True)
    opened = await fresh.wait("windows", lambda r: "addContactDialog" in r["visible"])
    assert not opened["detached"], opened
    await fresh.stop()
    print(
        "PASS real contact sync: request and refusal, acceptance/removal, alias search, profile, move/rename/delete group",
        flush=True,
    )


async def join_request_cases(ui, stack, url, a):
    group = (await a.ok("create_group", title="审批群", members=[2]))["conversation"]
    await a.ok("set_group_join_approval", conversation=group, required=True)
    token = (await a.ok("create_group_invite", conversation=group))["token"]
    applicant = await login(stack, url, "applicant", "f", True)
    await applicant.ok("join_group", token=token)
    await ui.wait("join_requests", lambda r: r["banner"] == "入群申请")
    await ui.call("join_requests", openBanner=True)
    rows = (await ui.wait("join_requests", lambda r: r["page"] and len(r["rows"]) == 1))["rows"]
    assert rows[0]["detail"] == "@applicant", rows
    user = rows[0]["user"]
    await ui.call("join_requests", accept=user)
    await ui.wait("join_requests", lambda r: r["rows"] and r["rows"][0]["resolved"] and r["rows"][0]["outcome"] == "已通过")
    await ui.wait("join_requests", lambda r: not r["banner"])
    members = await a.ok("get_members", conversation=group)
    assert user in [m["id"] for m in members["members"]], members
    await ui.wait("join_requests", lambda r: not r["rows"])
    await ui.call("join_requests", close=True)
    print("PASS join request banner, grouped sidebar page, inline approval with lingering outcome", flush=True)


async def main(root, binary):
    store = Store()
    db = root / "app.sqlite"
    with store.node(root / "silo") as (api, env):
        api.create_bucket(Bucket=store.bucket)
        with chat(db, env) as url:
            async with AsyncExitStack() as stack:
                a = await login(stack, url, "a", "a", True)
                b = await login(stack, url, "b", "b", True)
                await a.ok("send_friend_request", user=2)
                await b.ok("respond_friend_request", user=1, accept=True)
                d = (await a.ok("open_direct_conversation", user=2))["conversation"]

                async def group(name):
                    return (await b.ok("create_group", title=name, members=[1]))["conversation"]

                g, other = await group("资料"), await group("搜索")
                gate = Gate(url)
                async with serve(gate.handle, "127.0.0.1", 0) as proxy:
                    entry = f"ws://127.0.0.1:{proxy.sockets[0].getsockname()[1]}/ws"
                    ui = Desktop()
                    await ui.start(binary, root, entry)
                    try:
                        if sys.argv[2:] == ["contacts"]:
                            await contacts_cases(ui, stack, url, a, binary, root)
                            return
                        if sys.argv[2:] == ["join-requests"]:
                            await join_request_cases(ui, stack, url, a)
                            return
                        if sys.argv[2:] == ["transfer-order"]:
                            await transfer_order(ui, gate, b, g, d, root)
                            return
                        if sys.argv[2:] == ["transfers"]:
                            await transfers(ui, gate, a, b, g, d, root, db, binary, entry, url)
                            return
                        if sys.argv[2:] == ["pin"]:
                            await pin_cases(ui, gate, a, b, g)
                            return
                        if sys.argv[2:] == ["search"]:
                            await search_cases(ui, gate, a, b, other)
                            return
                        if sys.argv[2:] == ["outbox"]:
                            await outbox(ui, gate, a, b, d, root, db, binary, entry)
                            await outbox_queue(ui, gate, d, g, root, db, binary, entry)
                            return
                        if sys.argv[2:] == ["file-search"]:
                            await file_search(ui, gate, b)
                            return
                        if sys.argv[2:] == ["capture"]:
                            await capture_cases(ui, b)
                            return
                        if sys.argv[2:] == ["other-views"]:
                            await other_views(ui, gate, a, b, g, d)
                            return
                        await notifications(ui, gate, a, b, g, root)
                        await search_cases(ui, gate, a, b, other)
                        await other_views(ui, gate, a, b, g, d)
                        await outbox(ui, gate, a, b, d, root, db, binary, entry)
                        await outbox_queue(ui, gate, d, g, root, db, binary, entry)
                        await file_search(ui, gate, b)
                        await capture_cases(ui, b)
                        await transfers(ui, gate, a, b, g, d, root, db, binary, entry, url)
                        await pin_cases(ui, gate, a, b, g)
                        await join_request_cases(ui, stack, url, a)
                    finally:
                        await ui.stop()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        if "--private-bus" not in sys.argv:
            raise SystemExit(
                subprocess.call(["dbus-run-session", "--", sys.executable, __file__, *sys.argv[1:], "--private-bus"])
            )
        sys.argv.remove("--private-bus")

        async def run():
            root = Path(tmp)
            sink = await asyncio.create_subprocess_exec(
                sys.executable, str(Path(__file__).with_name("notification_sink.py")), tmp
            )
            try:
                await until(lambda: (root / "bus-ready").exists(), "private notification bus")
                await main(root, sys.argv[1])
            finally:
                sink.terminate()
                await sink.wait()

        asyncio.run(run())
