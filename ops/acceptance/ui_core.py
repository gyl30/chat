import argparse
import asyncio
import os
from pathlib import Path
import tempfile

from fixture import fixture


async def run_tests(url, data, *targets):
    test = await asyncio.create_subprocess_exec(
        "cargo", "test", "--locked", "-p", "chat-ui-core", *targets, "--", "--ignored",
        env=dict(os.environ, CHAT_TEST_URL=url, XDG_DATA_HOME=data, XDG_CONFIG_HOME=data,
                 CHAT_DISABLE_DESKTOP_NOTIFICATIONS="1", RUST_TEST_THREADS=os.environ.get("RUST_TEST_THREADS", "3")),
    )
    if await test.wait():
        raise RuntimeError("界面会话测试失败")


async def main(with_storage):
    binary = os.environ.get("CHAT_TEST_SERVER", "target/debug/chat-server")
    with tempfile.TemporaryDirectory() as data:
        if with_storage:
            from isolated import Store, chat

            root = Path(data)
            with Store().node(root / "objects") as (_, storage):
                with chat(root / "db", storage, server=binary, connection_slots=16) as url:
                    await run_tests(url, data, "--tests")
        else:
            async with fixture(binary) as (_, _, user, *_):
                url = f"ws://127.0.0.1:{user.ws.remote_address[1]}/ws"
                await run_tests(url, data, "--test", "session", "--test", "tools")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="在临时数据库上验证 Rust 界面共享层，CHAT_TEST_SERVER 可选择两种服务端。")
    parser.add_argument("--with-storage", action="store_true", help="启动隔离对象存储并验证多图重试")
    asyncio.run(main(parser.parse_args().with_storage))
