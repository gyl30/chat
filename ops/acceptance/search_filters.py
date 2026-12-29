import asyncio
import sqlite3

from fixture import fixture


async def check_page_ceiling(db, reader, owner, group):
    highest = 2**63 - 1
    with sqlite3.connect(db) as conn:
        conn.execute(
            "INSERT INTO messages(id,conversation_id,sender_id,body,created_at) VALUES(?,?,2,'上界',1)",
            (highest, group),
        )
        conn.execute("INSERT INTO message_mentions VALUES(?,1)", (highest,))
        conn.execute("INSERT INTO message_bookmarks VALUES(?,1,?,1)", (highest, highest))
        conn.execute(
            "INSERT INTO users(id,username,password_hash) VALUES(?,'applicant',printf('%060d',1))",
            (highest,),
        )
        conn.execute("INSERT INTO group_join_requests VALUES(?,?,1)", (group, highest))

    failures = []
    for client, method, key, params in (
        (reader, "get_messages", "messages", dict(conversation=group)),
        (reader, "search_all_messages", "messages", dict(mentions_me=True)),
        (reader, "list_message_bookmarks", "bookmarks", {}),
        (owner, "get_group_join_requests", "requests", dict(conversation=group)),
    ):
        for cursor in ({}, {"before": highest}):
            page = await client.ok(method, **params, **cursor)
            ids = [row.get("applicant", row)["id"] for row in page[key]]
            if ids != ([] if cursor else [highest]):
                failures.append((method, cursor, ids))
    assert not failures, failures
    print("PASS 首页包含最大编号，显式游标排除自身")


async def check_sparse_pages(db, reader, other, direct):
    hidden = (await other.ok("create_group", title="不可见", members=[3]))["conversation"]
    with sqlite3.connect(db) as conn:
        conn.executemany(
            "INSERT INTO messages(conversation_id,sender_id,body,created_at) VALUES(?,2,'稀疏关键词',1)",
            [(direct if n % 13 == 0 else hidden,) for n in range(1400)],
        )
        expected = [
            row[0]
            for row in conn.execute(
                "SELECT id FROM messages WHERE conversation_id=? AND body='稀疏关键词' ORDER BY id DESC", (direct,)
            )
        ]
    pages = []
    cursor = {}
    while cursor is not None:
        page = await reader.ok("search_all_messages", query="稀疏关键词", **cursor)
        pages.append([row["id"] for row in page["messages"]])
        cursor = {"before": page["next_before"]} if page.get("next_before") else None
    assert pages == [expected[:50], expected[50:100], expected[100:]], pages
    print("PASS 稀疏命中跨越最近消息范围时分页完整")


async def run():
    async with fixture() as (db, login, a, b, direct, _):
        c = await login("c", "c", True)
        await b.ok("send_friend_request", user=3)
        await c.ok("respond_friend_request", user=2, accept=True)
        group = (await b.ok("create_group", title="权限验证", members=[3]))[
            "conversation"
        ]
        with sqlite3.connect(db) as conn:
            start = 1767225600000
            conn.executemany(
                "INSERT INTO messages(conversation_id,sender_id,body,created_at) VALUES(?,?,?,?)",
                [(direct, 2, '中 文 %_ "sql" https://example', start)] * 51
                + [(direct, 2, "only uppercase HTTPS://example", start)]
                + [(direct, 2, "https://at-end", start + 86400000)]
                + [(group, 2, '中 文 %_ "sql" https://not-visible', start)] * 500,
            )
            ids = [
                r[0]
                for r in conn.execute(
                    "SELECT id FROM messages WHERE conversation_id=? AND body LIKE '中%' ORDER BY id DESC",
                    (direct,),
                )
            ]
            uppercase = conn.execute(
                "SELECT id FROM messages WHERE conversation_id=? AND body=?",
                (direct, "only uppercase HTTPS://example"),
            ).fetchone()[0]
        global_ids = [uppercase, *ids]
        await a.ok("hide_conversation", conversation=direct)
        scopes = await a.ok("message_search_scopes")
        assert any(row["id"] == direct and row["name"] == "b" for row in scopes)
        filters = dict(
            conversation=direct,
            sender=2,
            category="links",
            start=start,
            end=start + 86400000,
        )
        first = await a.ok("search_all_messages", **filters)
        assert [r["id"] for r in first["messages"]] == global_ids[:50]
        assert first["next_before"] == global_ids[49]
        second = await a.ok(
            "search_all_messages", before=first["next_before"], **filters
        )
        assert [r["id"] for r in second["messages"]] == global_ids[50:] and not second.get(
            "next_before"
        )
        history = await a.ok(
            "get_messages", category="links", conversation=direct, query="中 文"
        )
        assert [r["id"] for r in history["messages"]] == ids[:50][::-1] and history[
            "has_more"
        ]
        last = await a.ok(
            "get_messages",
            category="links",
            conversation=direct,
            query="中 文",
            before=ids[49],
        )
        assert [r["id"] for r in last["messages"]] == ids[50:] and not last["has_more"]
        for literal in ("%_", '"sql"', "中", " 文", " "):
            assert (await a.ok("search_all_messages", query=literal, **filters))[
                "messages"
            ]
        assert not (await a.ok("search_all_messages", query="中文", **filters))[
            "messages"
        ]
        assert not (
            await a.ok("search_all_messages", conversation=group, category="links")
        )["messages"]
        folded_id = (
            await b.ok("send_message", conversation=direct, text="前缀 KÄ中—İ，尾", client_id=919)
        )["id"]
        for query in ("kÄ中—i", "Kä中", "KÄ中—İ，尾", "中—i，尾", "前缀"):
            found = await a.ok("search_all_messages", conversation=direct, query=query)
            assert [row["id"] for row in found["messages"]] == [folded_id], query
            history_match = await a.ok("search_messages", conversation=direct, query=query)
            assert [row["id"] for row in history_match["messages"]] == [folded_id], query
        for query in ("kÄ文—i", "ä中，i", "前綴"):
            found = await a.ok("search_all_messages", conversation=direct, query=query)
            assert not found["messages"], query
        assert "error" in await a.ask("search_all_messages", query="")
        assert "error" in await a.ask("search_all_messages")
        await b.ok("delete_message", conversation=direct, message=ids[0])
        assert ids[0] not in [
            r["id"] for r in (await a.ok("search_all_messages", **filters))["messages"]
        ]
        await a.ok("clear_history", conversation=direct, through=uppercase)
        assert not (await a.ok("search_all_messages", **filters))["messages"]
        await b.ok("invite_group_members", conversation=group, members=[1])
        assert not (await a.ok("get_messages", conversation=group, category="links"))[
            "messages"
        ]
        fresh = (
            await b.ok(
                "send_message", conversation=group, text="https://joined", client_id=920
            )
        )["id"]
        assert [
            r["id"]
            for r in (
                await a.ok("search_all_messages", conversation=group, category="links")
            )["messages"]
        ] == [fresh]
        await b.ok("remove_group_member", conversation=group, user=1)
        assert "error" in await a.ask("get_messages", conversation=group, around=fresh)
        assert not (
            await a.ok("search_all_messages", conversation=group, category="links")
        )["messages"]
        await b.ok("invite_group_members", conversation=group, members=[1])
        assert not (await a.ok("get_messages", conversation=group, category="links"))[
            "messages"
        ]
        assert "error" in await a.ask("get_messages", conversation=group, around=fresh)
        await check_sparse_pages(db, a, b, direct)
        await check_page_ceiling(db, a, b, group)
        print(
            "PASS combined and filter-only global search, mixed-case schemes, literal spaces/%/_/quotes, hidden scope, dates, pagination and permission",
            flush=True,
        )


if __name__ == "__main__":
    asyncio.run(run())
