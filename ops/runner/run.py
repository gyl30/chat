import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile

from project import Project, Rejected, git, lock, names, store
from sandbox import BuildError, verify
from team import Team, materialize


def emit(**event):
    print(json.dumps(event, ensure_ascii=False), flush=True)


def progress(message):
    emit(progress=message)


def identifier(key):
    value = os.environ[key]
    if not value.isascii() or not value.isdecimal() or not 0 < int(value) < 2**63:
        raise Rejected("任务号无效")
    return value


def artifact(root, name, limit):
    path = root / name
    if (not path.is_file() or path.resolve(strict=True) != path
            or not 0 < path.stat().st_size <= limit):
        raise Rejected("构建产物不是符合大小限制的普通文件")
    return path


def package(project, config, directory, report, files, build):
    attachments = ["delivery.zip"]
    if preview := config.get("preview"):
        path = artifact(build, preview, 8 << 20)
        with path.open("rb") as stream:
            if stream.read(8) != b"\x89PNG\r\n\x1a\n":
                raise Rejected("预览文件不是 PNG")
        shutil.copyfile(path, directory / "preview.png")
        attachments.append("preview.png")
    patch = git(project.repo, "diff", "--no-ext-diff", "--no-textconv", report["base"], report["commit"])
    dest = directory / "delivery.tmp"
    with ZipFile(dest, "w", ZIP_DEFLATED) as archive:
        archive.writestr("report.json", json.dumps(report, ensure_ascii=False, indent=2))
        archive.writestr("changes.patch", patch)
        for name, text in files.items():
            archive.writestr("source/" + name, text)
        remaining = 120 << 20
        for name in config.get("artifacts", []):
            path = artifact(build, name, remaining)
            remaining -= path.stat().st_size
            archive.write(path, "build/" + name)
    if dest.stat().st_size > 128 << 20:
        raise Rejected("交付包过大")
    dest.replace(directory / "delivery.zip")
    return attachments


def develop(project, config, directory, state):
    team = Team(config, project, directory, state, progress)
    if "files" not in state:
        state.update(files=team.implement(), attempt=0)
        store(directory / "job.json", state)
    inputs = project.read(state["base"], project.inputs)
    if len(inputs) != len(project.inputs):
        raise Rejected("缺少配置的只读构建文件")
    while True:
        if "feedback" in state:
            if state["attempt"] >= state["budget"]:
                raise Rejected("达到自动修复上限，未交付。请检查本机任务记录")
            progress(f"正在修复 · 第 {state['attempt'] + 1} 轮")
            state["files"] = team.repair(state["files"], state["feedback"])
            state["attempt"] += 1
            state["history"] = state.get("history", [])[-4:] + [state.pop("feedback")[-2048:]]
            store(directory / "job.json", state)
        with tempfile.TemporaryDirectory(dir=os.environ.get("CHAT_SCRATCH_DIR")) as tmp:
            src, build = Path(tmp) / "src", Path(tmp) / "build"
            build.mkdir()
            materialize(src, inputs | state["files"])
            try:
                verify(src, build, config["build"], mounts=config.get("mounts", []),
                       env=config.get("env", {}), timeout=config.get("timeout", 180), progress=progress)
                approved, summary = team.review(state["files"])
            except BuildError as error:
                approved, summary = False, str(error)
            if approved:
                progress("审查通过，正在提交和打包")
                commit = project.commit(directory, state["base"], state["files"], state["source"])
                delta = git(project.repo, "diff", "--shortstat", state["base"], commit).strip()
                report = dict(base=state["base"], commit=commit, files=sorted(state["files"]), delta=delta,
                              repairs=state["attempt"], review=summary, checks=len(config["build"]))
                sources = {name: inputs[name] for name in config.get("publish_inputs", [])}
                items = package(project, config, directory, report, state["files"] | sources, build)
                state.update(report=report, attachments=items)
                store(directory / "job.json", state)
                return
            state["feedback"] = summary
            store(directory / "job.json", state)


def load(path):
    return json.loads(path.read_text())


def merge(project, fingerprint):
    target = identifier("CHAT_MERGE_ID")
    path = project.state / f"ready-{target}.json"
    receipt = load(path) if path.exists() else {}
    if receipt.get("config") != fingerprint:
        raise Rejected("找不到当前配置下通过验收的交付记录")
    result = receipt["report"]
    project.merge(result)
    directory = project.state / receipt["source"]
    for name in ("delivery.zip", "preview.png"):
        (directory / name).unlink(missing_ok=True)
    emit(text=f"任务 #{target} 已合并到 {project.branch} · `{result['commit'][:12]}`")


def checkpoint(project, path, source, fingerprint):
    context = os.environ["CHAT_CONTEXT"]
    prompt = sys.stdin.read().strip()
    if path.exists():
        state = load(path)
        if (state["config"], state["context"], state["prompt"]) != (fingerprint, context, prompt):
            raise Rejected("任务记录与来源不一致，不能恢复")
        return state
    base = start = project.head()
    if "CHAT_PARENT_ID" in os.environ:
        prev = project.state / f"ready-{identifier('CHAT_PARENT_ID')}.json"
        if prev.exists():
            old = load(prev)
            if old["context"] != context or old["config"] != fingerprint:
                raise Rejected("不能跨项目或上下文接续任务")
            start = old["report"]["commit"]
            if base not in (old["report"]["base"], start):
                raise Rejected("项目基线已变动，请新建任务")
    state = dict(config=fingerprint, context=context, source=source, prompt=prompt,
                 base=base, start=start)
    store(path, state)
    return state


def handle(config):
    project = Project(config)
    fingerprint = hashlib.sha256(json.dumps(config, sort_keys=True).encode()).hexdigest()
    if "CHAT_MERGE_ID" in os.environ:
        return merge(project, fingerprint)
    task, source = identifier("CHAT_UPDATE_ID"), identifier("CHAT_MESSAGE_ID")
    directory = project.state / source
    directory.mkdir(exist_ok=True)
    record = directory / "job.json"
    with lock(directory / "lock"):
        state = checkpoint(project, record, source, fingerprint)
        project.recover(directory)
        if "report" not in state:
            repairs = config.get("repairs", 2)
            state.setdefault("budget", repairs)
            if os.environ.get("CHAT_RETRY") == "1" and state.get("retry") != task:
                state.update(retry=task, budget=state.get("attempt", 0) + repairs)
                if not repairs:
                    state.pop("feedback", None)
                store(record, state)
            develop(project, config, directory, state)
        result = state["report"]
        for name in state["attachments"]:
            shutil.copyfile(directory / name, Path(os.environ["CHAT_OUTPUT_DIR"]) / name)
        receipt = dict(config=fingerprint, context=state["context"], report=result, source=source)
        store(project.state / f"ready-{task}.json", receipt)
        text = (f"**开发任务 #{task} 验收通过**\n\n"
                f"{result['checks']} 步检查通过 · 修复 {result['repairs']} 轮 · 独立审查通过\n\n"
                f"提交 `{result['commit'][:12]}` · 分支 `{project.branch}` 尚未合并\n\n"
                f"{result['delta']}\n\n"
                "交付包包含源码、补丁和验收记录。\n\n" +
                "\n".join(f"- `{name}`" for name in result["files"]))
        emit(text=text, waiting=True, files=state["attachments"])


def main(path):
    os.umask(0o077)
    config = load(path)
    agents = config["agents"]
    if (not isinstance(agents, dict) or not 1 <= len(agents) <= 8
            or any(not label.isidentifier() or len(label) > 32 for label in agents)):
        raise Rejected("需为 1 到 8 个开发角色指定名称和程序")
    if not isinstance(config["build"], list) or not config["build"]:
        raise Rejected("构建与测试命令不能为空")
    commands = [*agents.values(), config["reviewer"], *config["build"]]
    if "planner" in config:
        commands.append(config["planner"])
    for cmd in commands:
        if not isinstance(cmd, list) or not cmd or not cmd[0] or not all(isinstance(arg, str) for arg in cmd):
            raise Rejected("请用参数数组配置本机程序和构建命令")
    names(config.get("artifacts", []))
    if not set(names(config.get("publish_inputs", []))) <= set(config.get("inputs", [])):
        raise Rejected("只能随交付包发布清单内的只读文件")
    if config.get("preview"):
        names([config["preview"]])
    for key, default, low, high in (("repairs", 2, 0, 5), ("parallel", 2, 1, 4),
                                    ("model_timeout", 180, 1, 3600)):
        value = config.get(key, default)
        if type(value) is not int or not low <= value <= high:
            raise Rejected(f"{key} 超出配置范围")
    handle(config)


if __name__ == "__main__":
    try:
        main(Path(sys.argv[1]))
    except Rejected as error:
        emit(error=str(error))
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError, IndexError):
        emit(error="执行失败，请检查本机项目、工具链和模型输出格式")
