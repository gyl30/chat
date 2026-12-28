import asyncio
from contextlib import AsyncExitStack
import json
from pathlib import Path
import sys
import tempfile
from threading import Event

from websockets.exceptions import ConnectionClosed

from desktop import until
from isolated import Store, begin, chat, login, put
from s3_transport import direct, proxy


async def hold_attachment(client, room, upload, entered):
    payload = b"held while the same connection receives real notifications"
    part = await begin(client, room, upload, payload)
    etag = await asyncio.to_thread(put, part["url"], payload)
    await client.ok("confirm_attachment", upload=upload, number=part["number"], etag=etag)
    client.events.clear()
    completion = asyncio.create_task(client.ok("finish_attachment", upload=upload))
    assert await asyncio.to_thread(entered.wait, 5)
    return completion


async def verify_delivery(recipient, sender, reader, room, completion, release):
    ids = [
        (await sender.ok("send_message", conversation=room, client_id=1000 + i,
                         text=f"in-flight notification {i}"))["id"]
        for i in range(80)
    ]
    await sender.ok("edit_message", conversation=room, message=ids[0], text="edited during request")
    await sender.ok("delete_message", conversation=room, message=ids[1])
    await reader.ok("mark_read", conversation=room, message=ids[-1])

    def received():
        if completion.done():
            completion.result()
        return [
            event["params"]["id"] for event in recipient.events
            if event.get("method") == "message" and event["params"]["id"] in ids
        ]

    await until(lambda: len(received()) == len(ids), "80 notifications before releasing the request")
    assert received() == ids
    await until(lambda: sum(event.get("method") == "message_updated" for event in recipient.events) == 2,
                "edit and recall before releasing the request")
    await until(lambda: any(event.get("method") == "read" and event["params"]["message"] == ids[-1]
                           for event in recipient.events), "read position before releasing the request")
    pong = await recipient.ws.ping()
    await asyncio.wait_for(pong, 3)
    requests = list(range(recipient.ident + 1, recipient.ident + 81))
    for request_id in requests:
        await recipient.ws.send(json.dumps(dict(jsonrpc="2.0", id=request_id, method="get_conversations")))
    marker = (await sender.ok("send_message", conversation=room, client_id=1080,
                              text="notification while requests wait"))["id"]
    await until(lambda: any(event.get("method") == "message" and event["params"]["id"] == marker
                           for event in recipient.events), "notification behind pipelined requests")
    assert not completion.done()
    release.set()
    assert (await completion)["id"] > marker
    for request_id in requests:
        while True:
            reply = json.loads(await asyncio.wait_for(recipient.ws.recv(), 3))
            if "id" in reply:
                assert reply["id"] == request_id and "result" in reply, reply
                break
    print("PASS held attachment, 81 ordered notifications, edit/recall/read, ping/pong and 80 ordered pipelined RPCs", flush=True)



async def run(root):
    entered, release = Event(), Event()

    def stall(kind, _path):
        if kind == "POST multipart":
            entered.set()
            assert release.wait(20)

    store = Store()
    with store.node(root / "silo") as (_, storage), proxy(storage, before_forward=stall) as (config, *_):
        with (root / "server.log").open("wb") as server_log, chat(root / "chat.sqlite", config, output=server_log) as url:
            async with AsyncExitStack() as stack:
                recipient, room = await direct(stack, url)
                sender = await login(stack, url, "b", "c")
                manager = await login(stack, url, "a", "d")
                sessions = (await manager.ok("list_login_sessions"))["sessions"]
                recipient_session = next(row["id"] for row in sessions if not row["current"])
                completion = await hold_attachment(recipient, room, 987, entered)
                try:
                    await verify_delivery(recipient, sender, manager, room, completion, release)
                finally:
                    release.set()
                    await asyncio.gather(completion, return_exceptions=True)
                    with (root / "client-evidence.jsonl").open("w") as evidence:
                        for event in recipient.events:
                            print(json.dumps(event), file=evidence)

                entered.clear()
                release.clear()
                completion = await hold_attachment(recipient, room, 988, entered)
                try:
                    assert (await manager.ok("revoke_login_session", session=recipient_session))["changed"]
                    closed, = await asyncio.wait_for(asyncio.gather(completion, return_exceptions=True), 3)
                    assert isinstance(closed, ConnectionClosed), closed
                    assert (await manager.ok("get_messages", conversation=room))["messages"]
                finally:
                    release.set()
                    await asyncio.gather(completion, return_exceptions=True)

                recipient = await login(stack, url, "a", "a")
                entered.clear()
                release.clear()
                completion = await hold_attachment(recipient, room, 989, entered)
                try:
                    recipient.ws.transport.abort()
                    closed, = await asyncio.wait_for(asyncio.gather(completion, return_exceptions=True), 3)
                    assert isinstance(closed, ConnectionClosed), closed
                    assert (await manager.ok("get_messages", conversation=room))["messages"]
                finally:
                    release.set()
                    await asyncio.gather(completion, return_exceptions=True)
                print("PASS revoked and disconnected requests closed while the Silo call was still held", flush=True)


if __name__ == "__main__":
    if len(sys.argv) > 1:
        asyncio.run(run(Path(sys.argv[1])))
    else:
        with tempfile.TemporaryDirectory(prefix="chat-inflight-notifications-") as scratch:
            asyncio.run(run(Path(scratch)))
