import argparse
import asyncio
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from urllib.request import urlopen
from zipfile import ZipFile

from fixture import fixture

RUNNER = Path(__file__).resolve().parents[1] / "runner"
sys.path.insert(0, str(RUNNER))
from sample import PNG, sample


def git(repo, *args):
    return subprocess.check_output(["git", "-C", repo, *args])


def head(repo):
    return git(repo, "rev-parse", "HEAD").decode().strip()


def verify_package(path, repo, base, example):
    with ZipFile(path) as bundle:
        assert bundle.testzip() is None
        info = json.loads(bundle.read("report.json"))
        commit = info["commit"]
        assert info["base"] == base and re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", commit)
        assert commit != base
        git(repo, "merge-base", "--is-ancestor", base, commit)
        assert bundle.read("changes.patch") == git(repo, "diff", "--no-ext-diff", "--no-textconv", base, commit)
        sources = [name for name in bundle.namelist() if name.startswith("source/") and not name.endswith("/")]
        assert sources and sorted(sources) == sorted("source/" + name for name in info["files"])
        for name in sources:
            file = name.removeprefix("source/")
            assert bundle.read(name) == git(repo, "show", f"{commit}:{file}"), name
        if example:
            assert bundle.read("build/answer") == b"passed"
            assert bundle.read("source/a.py") == b"ok"
            assert bundle.read("source/b.py") == b"second"
        print(f"PASS {len(sources)} source files match {commit}")
        return commit


async def download(client, group, message, output):
    file = message["attachment"]
    name = file["filename"]
    assert name in {"delivery.zip", "preview.png"}
    link = await client.ok("get_attachment", conversation=group, message=message["id"])
    with urlopen(link["url"], timeout=15) as response:
        data = response.read()
    assert len(data) == file["size"] == link["size"]
    assert hashlib.sha256(data).hexdigest() == link["checksum"]
    with (output / name).open("xb") as stored:
        stored.write(data)
    print("PASS download", name, len(data), "bytes")


async def invoke(command, env, pause=None):
    proc = await asyncio.create_subprocess_exec(*command, *([] if pause else ["--once"]), env=env)
    try:
        if pause:
            await asyncio.wait_for(pause(), 20)
        else:
            status = await asyncio.wait_for(proc.wait(), 1240)
            assert status == 0, status
    finally:
        if proc.returncode is None:
            proc.terminate()
            await proc.wait()


async def exercise(args, storage, output, config, repo):
    base = head(repo)
    prompt = args.prompt_file.read_text().strip() if args.config else "构建并交付示例"
    async with fixture(storage=storage, bind="127.0.0.1", max_queue=None) as (db, _, owner, peer, _, _):
        group = (await owner.ok("create_group", title="交付验收", members=[2]))["conversation"]
        issued = await owner.ok("create_bot", name="开发助手")
        bot = issued["bot"]
        await owner.ok("set_bot_binding", conversation=group, bot_id=bot["id"], alias="dev",
                       can_send=True, can_receive=True, can_upload=True)
        env = dict(os.environ, TMPDIR=str(db.parent), CHAT_BOT_URL=f"http://127.0.0.1:{owner.ws.remote_address[1]}",
                   CHAT_BOT_TOKEN=issued["token"])
        bridge = db.parent / "bridge.json"
        session = dict(program=sys.executable, args=["-B", str(RUNNER / "run.py"), str(config)], adapter="runner",
                       stream=True, timeout_seconds=1200)
        bridge.write_text(json.dumps(dict(
            state=str(db.parent / "state.json"), offset=0, default="dev", report_state=True,
            sessions={"dev": session}, groups={str(group): dict(users=[1, 2], sessions=["dev"])},
        )))
        command = [os.environ["CHAT_BOT_BIN"], "bridge", bridge]

        async def phases():
            return {entry["task"]: entry["phase"] for entry in (await owner.ok("agent_inbox"))["entries"]
                    if entry["bot_id"] == bot["id"] and entry["task"]}

        async def send(number, text, private=False):
            actor = owner if private else peer
            room = bot["conversation"] if private else group
            sent = await actor.ok("send_message", conversation=room, client_id=number,
                                  text=text if private else "@dev " + text)
            await invoke(command, env)
            rows = (await actor.ok("get_messages", conversation=room))["messages"]
            replies = [row for row in rows if row["from"] == bot["id"] and (row["reply"] or {}).get("id") == sent["id"]]
            return sent["id"], replies

        if args.pause:
            start = await peer.ok("send_message", conversation=group, client_id=90, text="@dev " + prompt)
            source = start["id"]

            async def pause():
                calls = config.parent / "calls"
                while not calls.exists() or "repair" not in calls.read_text():
                    if (await phases()).get(source) in {"Failed", "Cancelled", "TimedOut"}:
                        rows = (await peer.ok("get_messages", conversation=group))["messages"]
                        raise AssertionError([m["text"] for m in rows if m["from"] == bot["id"]])
                    await asyncio.sleep(0.05)
                assert await phases() == {source: "Running"}
                await peer.ok("send_message", conversation=group, client_id=91, text=f"@dev /pause {source}")
                while await phases() != {source: "Paused"}:
                    await asyncio.sleep(0.05)

            await invoke(command, env, pause)
            prompt = f"/resume {source}"
            print("PASS paused during build, restarting bridge")

        task, replies = await send(101, prompt)
        answer, = [m for m in replies if not m["attachment"]]
        (output / "reply.md").write_text(answer["text"])
        assert (await phases())[task] == "WaitingReply", answer["text"]
        assert f"/merge {task}" in answer["text"] and f"/continue {task}" in answer["text"]
        edits = [e["params"]["text"] for e in peer.events if e.get("method") == "message_updated"
                 and e["params"]["id"] == answer["id"]]
        assert any(f"chat-action:/pause/{task}" in text for text in edits), "missing runner progress"
        print("PASS group progress and delivery", task, flush=True)
        rows = (await peer.ok("get_messages", conversation=group))["messages"]
        for row in rows:
            if row["attachment"] and row["from"] == bot["id"]:
                assert row["reply"]["id"] == (source if args.pause else task)
                await download(peer, group, row, output)
        commit = verify_package(output / "delivery.zip", repo, base, not args.config)
        preview = output / "preview.png"
        if not args.config:
            assert preview.read_bytes() == PNG
            calls = (config.parent / "calls").read_text().splitlines()
            assert calls.count("plan") == 1 and calls.count("develop") == 2, calls
            assert "repair" in calls and calls[-1] == "review", calls
        elif args.preview or preview.exists():
            from PIL import Image

            with Image.open(preview) as image:
                assert image.format == "PNG"
                image.verify()

        request = f"/merge {task}"
        _, rejected = await send(102, request)
        assert len(rejected) == 1 and "私聊" in rejected[0]["text"], rejected
        assert await phases() == {task: "WaitingReply"}
        assert head(repo) == base and not git(repo, "status", "--porcelain")
        print("PASS group merge rejected")
        if not args.config or args.merge:
            merge, confirmation = await send(103, request, private=True)
            assert len(confirmation) == 1
            assert await phases() == {task: "Completed", merge: "Completed"}, confirmation
            assert head(repo) == commit and not git(repo, "status", "--porcelain")
            (output / "merge.md").write_text(confirmation[0]["text"])
            await send(104, request, private=True)
            assert await phases() == {task: "Completed", merge: "Completed"}
            print("PASS private owner confirmation", commit)


def main():
    parser = argparse.ArgumentParser(description="通过隔离 Chat 群组验收开发交付")
    parser.add_argument("--config", type=Path, help="真实 Runner 配置，仅限临时测试仓库")
    parser.add_argument("--prompt-file", type=Path)
    parser.add_argument("--out", type=Path, help="空目录，保存下载文件和答复")
    parser.add_argument("--preview", action="store_true", help="要求交付有效 PNG 预览")
    parser.add_argument("--merge", action="store_true", help="由 Bot 所有者确认快进临时仓库")
    parser.add_argument("--pause", action="store_true", help="在样例构建时暂停，重启 bridge 后再恢复")
    args = parser.parse_args()
    if not __debug__:
        parser.error("请启用 Python 断言")
    if args.config and args.pause:
        parser.error("--pause 仅适用于内置样例")
    if bool(args.config) != bool(args.prompt_file):
        parser.error("--config 和 --prompt-file 需一起提供")
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        if args.config:
            if not args.out:
                parser.error("真实验收需要 --out 保存结果")
            config = args.config.resolve()
        else:
            config = root / "runner.json"
            config.write_text(json.dumps(sample(root, slow=True)))
        settings = json.loads(config.read_text())
        repo = Path(settings["repo"]).resolve()
        state = Path(settings["state"]).resolve()
        output = (args.out or root / "out").resolve()
        roots = [Path(tempfile.gettempdir()).resolve(), Path("/tmp").resolve()]
        if not (repo / ".git").is_dir() or (repo / ".git").is_symlink():
            parser.error("只允许临时目录中的独立测试仓库")
        for path in (repo, state, output):
            if not any(temp in path.parents for temp in roots) or path.is_relative_to(RUNNER.parents[1]):
                parser.error("仓库、状态和输出路径必须位于 Chat 之外的临时目录")
        if output.is_relative_to(repo) or state.is_relative_to(repo) or output == state:
            parser.error("仓库、状态和输出目录必须分开")
        output.mkdir(parents=True, exist_ok=True)
        if any(output.iterdir()):
            parser.error("--out 必须是空目录")
        from isolated import Store

        with Store().node(root / "objects") as (_, storage):
            asyncio.run(exercise(args, storage, output, config, repo))


if __name__ == "__main__":
    main()
