"""Scoped shared-file query fault and UI checks for one isolated Qt actor.

The real backend reply is replaced once; this is an application-layer fault,
not evidence of a naturally occurring backend outage. No packets are logged.
"""

import asyncio
from contextlib import asynccontextmanager
import json

from websockets.asyncio.server import serve
from websockets.exceptions import ConnectionClosed

from fixture import connect
from soak_interactions import observe, text_digest

HISTORY_CYCLE = 12
HISTORY_ERROR = "QA shared-file query failed"


class HistoryFault:
    def __init__(self, upstream):
        self.upstream = upstream
        self.target = None
        self.injections = 0

    def arm(self, conversation, query):
        if self.target or self.injections:
            raise ValueError("only one shared-file fault is permitted per stage")
        self.target = (conversation, query)

    async def handle(self, downstream):
        async with connect(self.upstream) as server:
            pending = set()

            async def requests():
                async for packet in downstream:
                    request = json.loads(packet)
                    params = request.get("params", {})
                    if (self.target and request.get("method") == "get_messages" and params.get("category") == "files" and
                            self.target == (params.get("conversation"), params.get("query"))):
                        pending.add(request["id"])
                    await server.send(packet)

            async def replies():
                async for packet in server:
                    reply = json.loads(packet)
                    if reply.get("id") in pending:
                        pending.discard(reply["id"])
                        if self.target and "result" in reply:
                            self.target = None
                            self.injections += 1
                            reply.pop("result")
                            reply["error"] = {"code": -32000, "message": HISTORY_ERROR}
                            packet = json.dumps(reply)
                    await downstream.send(packet)

            tasks = [asyncio.create_task(fn()) for fn in (requests, replies)]
            try:
                done, _ = await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
                for task in done:
                    try:
                        task.result()
                    except ConnectionClosed:
                        # The scoped client is SIGKILLed once; an abrupt EOF is normal.
                        pass
            finally:
                for task in tasks:
                    task.cancel()
                await asyncio.gather(*tasks, return_exceptions=True)

    @asynccontextmanager
    async def start(self):
        async with serve(self.handle, "127.0.0.1", 0, max_size=8 * 1024**2) as listener:
            yield f"ws://127.0.0.1:{listener.sockets[0].getsockname()[1]}/ws"


async def history_slot(ui, fault, conversation, message, name, record, deadline):
    if not message:
        return
    await ui.call("history", open=True, conv=conversation)
    try:
        async def opened():
            return (await ui.call("history"))["open"]

        if not await observe(opened, deadline):
            return
        await ui.call("history", tab=2)
        record("transfer_history_search_intent", conversation=conversation, message=message, query_sha256=text_digest(name))
        fault.arm(conversation, name)
        await ui.call("history", query=name)

        async def failed():
            state = await ui.call("history")
            return fault.injections == 1 and state.get("statusVisible") and HISTORY_ERROR in state.get("status", "")

        if not await observe(failed, deadline):
            return
        record("transfer_history_error", conversation=conversation, message=message, injected_replies=fault.injections)
        await ui.call("history", query=name)

        async def found():
            state = await ui.call("history")
            return [r["id"] for r in state.get("rows", [])] == [message] and not state["statusVisible"] and not state["more"]

        if not await observe(found, deadline):
            return
        record("transfer_history_retried", conversation=conversation, message=message)
        await ui.call("history", query=name + "-no-such-file")

        async def empty():
            state = await ui.call("history")
            return state.get("widgetRows") == 0 and state.get("status") == "" and not state["statusVisible"] and not state["more"]

        if await observe(empty, deadline):
            record("transfer_history_empty", conversation=conversation, message=message)
    finally:
        await ui.call("history", close=True)
