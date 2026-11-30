"""Confirm an uploaded part after a real, one-shot S3 TCP connection refusal."""

import asyncio
from contextlib import AsyncExitStack, ExitStack
from pathlib import Path
import socket
from tempfile import TemporaryDirectory
from urllib.request import urlopen

from isolated import Store, begin, chat, put
from s3_transport import direct, proxy


async def wait_for_refusal(output):
    while True:
        # Check both current and baseline formats, without relying on timing the RPC.
        text = output.read_text()
        if 'S3 GET connect failed; retrying once' in text or 'S3 GET failed: Could not connect to server' in text:
            return
        await asyncio.sleep(0.005)


async def verify(root):
    output = root / 'server.log'
    with Store().node(root / 'silo') as (_, storage), output.open('w') as log, ExitStack() as route:
        env, *_ = route.enter_context(proxy(storage))
        port = int(env['CHAT_S3_ENDPOINT'].rsplit(':', 1)[1])
        with chat(root / 'chat.sqlite', env, output=log) as url:
            async with AsyncExitStack() as clients:
                sender, conversation = await direct(clients, url)
                payload = b'unchanged multipart bytes across a refused connection'
                part = await begin(sender, conversation, 100, payload)
                etag = await asyncio.to_thread(put, part['url'], payload)
                route.close()
                # Verify nothing is listening before the first ListParts attempt.
                with socket.socket() as sock:
                    assert sock.connect_ex(('127.0.0.1', port)) != 0
                confirmation = asyncio.create_task(sender.ask('confirm_attachment', upload=100, number=part['number'], etag=etag))
                try:
                    await asyncio.wait_for(wait_for_refusal(output), 4)
                finally:
                    route.enter_context(proxy(storage, listen_port=port))
                    reply = await asyncio.wait_for(confirmation, 6)
                assert 'result' in reply, 'single S3 TCP refusal caused confirmation to fail'
                published = await sender.ok('finish_attachment', upload=100)
                attachment = await sender.ok('get_attachment', conversation=conversation, message=published['id'])
                with urlopen(attachment['url'], timeout=4) as response:
                    assert response.read() == payload
    print('PASS real Silo: one ListParts TCP refusal, same upload confirmed and published, exact bytes downloaded')


if __name__ == '__main__':
    with TemporaryDirectory(prefix='chat-s3-connect-retry-') as path:
        asyncio.run(verify(Path(path)))
