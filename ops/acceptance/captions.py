import asyncio
from contextlib import AsyncExitStack
from pathlib import Path
import sqlite3
import tempfile

from isolated import Store, begin, chat, login, put


def rows(db, query, *args):
    with sqlite3.connect(db) as conn:
        return conn.execute(query, args).fetchall()


async def upload(user, conversation, ident, data, name="shot.png", kind="image/png"):
    part = await begin(user, conversation, ident, data, name, kind)
    await user.ok(
        "confirm_attachment", upload=ident, number=1, etag=put(part["url"], data)
    )


async def rejected(user, method, **params):
    response = await user.ask(method, **params)
    assert "error" in response, (method, params, response)
    return response["error"]


async def main(root):
    store = Store()
    db = root / "captions.sqlite3"
    with store.node(root / "silo") as (s3, storage):
        s3.create_bucket(Bucket=store.bucket)
        with chat(db, storage) as url:
            async with AsyncExitStack() as users:
                a = await login(users, url, "a", "a", True)
                b = await login(users, url, "b", "b", True)
                await a.ok("send_friend_request", user=2)
                await b.ok("respond_friend_request", user=1, accept=True)
                conv = (await a.ok("open_direct_conversation", user=2))["conversation"]

                await upload(a, conv, 11, b"caption image")
                for caption in ("", "   ", "x" * 1025, "a\0b"):
                    await rejected(a, "finish_attachment", upload=11, caption=caption)
                await rejected(
                    a, "send_message", conversation=conv, client_id=12, text="t", caption="c"
                )
                caption = "看这张图 Caption"
                sent = await a.ok("finish_attachment", upload=11, caption=caption)
                assert sent["caption"] == caption and sent["text"] == "shot.png", sent
                assert sent["attachment"]["media_type"] == "image/png", sent
                again = await a.ok("finish_attachment", upload=11, caption="另一个")
                assert again["id"] == sent["id"] and again["caption"] == caption, again
                await asyncio.sleep(0.2)
                assert (await b.ok("get_messages", conversation=conv))["messages"][-1][
                    "caption"
                ] == caption
                print("PASS caption publication, validation and idempotent retry", flush=True)

                await upload(a, conv, 13, b"plain image", "plain.png")
                plain = await a.ok("finish_attachment", upload=13)
                assert plain["caption"] is None, plain
                assert rows(db, "SELECT caption FROM messages WHERE id=?", plain["id"]) == [
                    (None,)
                ]

                found = await b.ok("search_messages", conversation=conv, query="caption")
                assert [m["id"] for m in found["messages"]] == [sent["id"]], found
                hits = (await b.ok("search_all_messages", query="这张图"))["messages"]
                assert [h["id"] for h in hits] == [sent["id"]], hits
                assert caption in hits[0]["snippet"], hits
                hits = (await b.ok("search_all_messages", query="shot.png"))["messages"]
                assert hits and hits[0]["snippet"].startswith("shot.png"), hits
                images = await b.ok(
                    "get_messages", conversation=conv, query="caption", category="images"
                )
                assert [m["id"] for m in images["messages"]] == [sent["id"]], images
                print("PASS caption search, snippets and image category", flush=True)

                await upload(a, conv, 14, b"latest image", "latest.png")
                latest = await a.ok("finish_attachment", upload=14, caption="最新说明")
                listing = (await b.ok("get_conversations"))["conversations"]
                room = next(c for c in listing if c["id"] == conv)
                assert room["last"]["id"] == latest["id"], room
                assert room["last"]["caption"] == "最新说明", room
                print("PASS caption in conversation list", flush=True)

                forwarded = await b.ok(
                    "send_message", conversation=conv, client_id=21, forward=sent["id"]
                )
                assert forwarded["caption"] == caption, forwarded
                bundle = await b.ok(
                    "send_message",
                    conversation=conv,
                    client_id=22,
                    bundle=[sent["id"], plain["id"]],
                )
                assert "看这张图" in bundle["text"], bundle
                items = (
                    await b.ok(
                        "get_forwarded_messages", conversation=conv, message=bundle["id"]
                    )
                )["items"]
                assert [i["caption"] for i in items] == [caption, ""], items
                print("PASS caption in forward and chat bundle", flush=True)

                await rejected(
                    a, "edit_message", conversation=conv, message=sent["id"], text="改"
                )
                await a.ok("delete_message", conversation=conv, message=sent["id"])
                assert rows(db, "SELECT caption FROM messages WHERE id=?", sent["id"]) == [
                    (None,)
                ]
                after = await b.ok("get_messages", conversation=conv)
                gone = next(m for m in after["messages"] if m["id"] == sent["id"])
                assert gone["deleted"] and gone["caption"] is None, gone
                found = await b.ok("search_messages", conversation=conv, query="Caption")
                ids = [m["id"] for m in found["messages"]]
                assert ids == [forwarded["id"], bundle["id"]], found
                print("PASS caption is not editable and is erased on delete", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-captions-") as directory:
        asyncio.run(main(Path(directory)))
