import asyncio
from contextlib import AsyncExitStack
import hashlib
from pathlib import Path
import tempfile

from isolated import Client, Store, chat, connect, login, put

INVALID = -32602
BLOCKED_BY_PEER = -32020
PEER_BLOCKED = -32021
DELETED = -32022
UPLOAD_UNAVAILABLE = -32008
VOICE = "audio/mp4"
WAVE = "00112233445566778899aabbccddeeff"
AUDIO = b"\x00\x00\x00\x20ftypM4A voice payload"


def voice(duration_ms=3000, waveform=WAVE):
    return dict(duration_ms=duration_ms, waveform=waveform)


def begin_params(conversation, client_id, data=AUDIO, **overrides):
    params = dict(
        conversation=conversation,
        client_id=client_id,
        size=len(data),
        filename="voice.m4a",
        media_type=VOICE,
        checksum=hashlib.sha256(data).hexdigest(),
        voice=voice(),
    )
    params.update(overrides)
    return {k: v for k, v in params.items() if v is not ...}


async def refused(client, code, method, **params):
    response = await client.ask(method, **params)
    assert response.get("error", {}).get("code") == code, (method, params, response)
    return response["error"]


async def upload(client, conversation, client_id, data=AUDIO, **overrides):
    grant = await client.ok("begin_attachment", **begin_params(conversation, client_id, data, **overrides))
    await client.ok("confirm_attachment", upload=client_id, number=1, etag=put(grant["url"], data))


async def send_voice(client, conversation, client_id, **overrides):
    await upload(client, conversation, client_id, **overrides)
    return await client.ok("finish_attachment", upload=client_id)


async def validation(a, conv):
    cases = [
        dict(voice=...),
        dict(voice=None),
        dict(media_type="application/octet-stream"),
        dict(media_type="audio/mpeg"),
        dict(voice=voice(0)),
        dict(voice=voice(-1)),
        dict(voice=voice(600001)),
        dict(voice=voice(waveform="")),
        dict(voice=voice(waveform="0")),
        dict(voice=voice(waveform="abc")),
        dict(voice=voice(waveform="AB")),
        dict(voice=voice(waveform="zz")),
        dict(voice=voice(waveform="00" * 65)),
        dict(voice=dict(duration_ms=3000)),
        dict(voice=dict(waveform=WAVE)),
        dict(voice=dict(voice(), extra=1)),
        dict(voice=voice(duration_ms="3000")),
        dict(voice=[3000, WAVE]),
        dict(size=8 * 1024 * 1024 + 1),
    ]
    for ident, overrides in enumerate(cases, 100):
        await refused(a, INVALID, "begin_attachment", **begin_params(conv, ident, **overrides))
    plain = begin_params(conv, 140, media_type="application/octet-stream", voice=None)
    await a.ok("begin_attachment", **plain)
    accepted = [
        dict(voice=voice(1, "00")),
        dict(voice=voice(600000, "ff" * 64)),
        dict(size=8 * 1024 * 1024),
    ]
    for ident, overrides in enumerate(accepted, 141):
        await a.ok("begin_attachment", **begin_params(conv, ident, **overrides))
    await refused(a, UPLOAD_UNAVAILABLE, "begin_attachment", **begin_params(conv, 141, voice=voice(2, "00")))
    for ident in (140, 141, 142, 143):
        assert (await a.ok("cancel_attachment", upload=ident)) == {"cancelled": True}
    print("PASS begin_attachment enforces voice media type, duration, waveform and size bounds", flush=True)


def only(events, method):
    return [e["params"] for e in events if e.get("method") == method]


async def publication(a, b, conv, unbound):
    await upload(a, conv, 200)
    await refused(a, INVALID, "finish_attachment", upload=200, caption="语音说明")
    incomplete = await refused(unbound, UPLOAD_UNAVAILABLE, "finish_attachment", upload=200)
    assert incomplete["message"] == "Attachment upload incomplete", incomplete
    b.events.clear()
    sent = await a.ok("finish_attachment", upload=200)
    expected = dict(duration_ms=3000, waveform=WAVE)
    assert sent["attachment"]["media_type"] == VOICE and sent["attachment"]["voice"] == expected, sent
    assert sent["caption"] is None, sent
    again = await a.ok("finish_attachment", upload=200)
    assert again["id"] == sent["id"] and again["attachment"]["voice"] == expected, again
    receipt = await unbound.ok("finish_attachment", upload=200)
    assert receipt["id"] == sent["id"] and receipt["attachment"]["voice"] == expected, receipt
    replay = await a.ok("begin_attachment", **begin_params(conv, 200))
    assert replay["message"]["attachment"]["voice"] == expected, replay
    history = (await b.ok("get_messages", conversation=conv))["messages"]
    assert history[-1]["id"] == sent["id"] and history[-1]["attachment"]["voice"] == expected, history[-1]
    pushed = [m for m in only(b.events, "message") if m["id"] == sent["id"]]
    assert pushed and pushed[0]["attachment"]["voice"] == expected, b.events
    room = next(c for c in (await b.ok("get_conversations"))["conversations"] if c["id"] == conv)
    assert room["last"]["id"] == sent["id"] and room["last"]["attachment"]["voice"] == expected, room
    reply = await b.ok("send_message", conversation=conv, client_id=201, text="收到", reply_to=sent["id"])
    assert reply["reply"]["id"] == sent["id"], reply
    print("PASS voice payload reaches sender, history, live notification and conversation list; caption is refused", flush=True)
    return sent


async def plain_attachments(a, b, conv):
    data = b"plain file"
    await upload(a, conv, 300, data, filename="notes.m4a", media_type="application/octet-stream", voice=...)
    plain = await a.ok("finish_attachment", upload=300)
    assert "voice" in plain["attachment"] and plain["attachment"]["voice"] is None, plain
    history = (await b.ok("get_messages", conversation=conv))["messages"]
    assert history[-1]["attachment"]["voice"] is None, history[-1]
    print("PASS ordinary attachments carry voice null", flush=True)
    return plain


async def copies(a, b, conv, sent, plain):
    forwarded = await b.ok("send_message", conversation=conv, client_id=400, forward=sent["id"])
    assert forwarded["attachment"]["voice"] == sent["attachment"]["voice"], forwarded
    assert forwarded["attachment"]["object_key"] == sent["attachment"]["object_key"], forwarded
    bundle = await b.ok("send_message", conversation=conv, client_id=401, bundle=[sent["id"], plain["id"]])
    assert "[语音] 0:03" in bundle["text"], bundle
    items = (await a.ok("get_forwarded_messages", conversation=conv, message=bundle["id"]))["items"]
    assert [i["voice"] for i in items] == [sent["attachment"]["voice"], None], items
    assert items[0]["media_type"] == VOICE, items
    nested = await a.ok("send_message", conversation=conv, client_id=402, forward=forwarded["id"])
    assert nested["attachment"]["voice"] == sent["attachment"]["voice"], nested
    print("PASS forward and chat bundles keep voice metadata", flush=True)
    return forwarded, nested


async def categories(b, conv, voices, plain):
    files = (await b.ok("get_messages", conversation=conv, category="files"))["messages"]
    assert [m["id"] for m in files] == [plain["id"]], files
    images = (await b.ok("get_messages", conversation=conv, category="images"))["messages"]
    assert images == [], images
    every = [m["id"] for m in (await b.ok("get_messages", conversation=conv))["messages"]]
    assert all(v in every for v in voices), every
    found = (await b.ok("search_all_messages", category="files"))["messages"]
    assert [h["id"] for h in found] == [plain["id"]], found
    print("PASS shared content file category excludes voice messages", flush=True)


async def refusals(users, url, a, b, conv):
    await upload(a, conv, 500)
    assert (await b.ok("block_user", user=1)) == dict(changed=True)
    await refused(a, BLOCKED_BY_PEER, "begin_attachment", **begin_params(conv, 501))
    await refused(b, PEER_BLOCKED, "begin_attachment", **begin_params(conv, 502))
    finished = await a.ask("finish_attachment", upload=500)
    assert "error" in finished, finished
    assert (await b.ok("unblock_user", user=1)) == dict(changed=True)
    print("PASS blocked direct chats refuse voice uploads in both directions", flush=True)

    c = await login(users, url, "c", "c", True)
    await a.ok("send_friend_request", user=3)
    await c.ok("respond_friend_request", user=1, accept=True)
    gone = (await a.ok("open_direct_conversation", user=3))["conversation"]
    await upload(a, gone, 600)
    assert (await c.ok("delete_account", password="pass")) == {"deleted": True}
    await refused(a, DELETED, "begin_attachment", **begin_params(gone, 601))
    finished = await a.ask("finish_attachment", upload=600)
    assert "error" in finished, finished
    print("PASS voice uploads are refused once the peer account is deleted", flush=True)


async def main(root):
    store = Store()
    with store.node(root / "silo") as (s3, storage):
        s3.create_bucket(Bucket=store.bucket)
        with chat(root / "voice.sqlite3", storage) as url:
            async with AsyncExitStack() as users:
                a = await login(users, url, "a", "a", True)
                b = await login(users, url, "b", "b", True)
                await a.ok("send_friend_request", user=2)
                await b.ok("respond_friend_request", user=1, accept=True)
                conv = (await a.ok("open_direct_conversation", user=2))["conversation"]
                await validation(a, conv)
                async with connect(url) as ws:
                    unbound = Client(ws)
                    assert (await unbound.ok("authenticate", username="a", password="pass"))["authenticated"]
                    sent = await publication(a, b, conv, unbound)
                plain = await plain_attachments(a, b, conv)
                forwarded, nested = await copies(a, b, conv, sent, plain)
                await categories(b, conv, [sent["id"], forwarded["id"], nested["id"]], plain)
                await refusals(users, url, a, b, conv)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="chat-voice-") as directory:
        asyncio.run(main(Path(directory)))
