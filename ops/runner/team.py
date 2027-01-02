from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from dataclasses import dataclass
import json
import os
import subprocess
import tempfile

from project import Rejected, names, store


@dataclass(frozen=True)
class Assignment:
    agent: str
    task: str
    files: list[str]


INSTRUCTIONS = {
    "plan": '拆分任务，每个可编辑文件交给一人，禁止重复。返回 {"tasks":[{"agent":"角色名","task":"子任务","files":["文件路径"]}]}。',
    "develop": '完成子任务。返回 {"files":{"文件路径":"完整文件内容"}}，只能修改 assigned 中的文件。',
    "repair": '根据反馈修复所有相关文件。返回 {"files":{"文件路径":"完整文件内容"}}，仅列出实际修改的文件。保留已修正的行为，避免重复之前的错误。',
    "review": '独立审查 proposed 中的代码是否符合 request。仅有明确缺陷才拒绝。仅返回 {"approved":true,"summary":"审查结论或可复现问题"}，如有问题改为 false。summary 用一句话，不超过 150 字。',
}


def ask(cmd, timeout, role, **context):
    payload = dict(role=role, **context)
    payload["instruction"] = INSTRUCTIONS[role] + " 不调用工具，只返回严格 JSON，不要 Markdown 或其他说明。"
    for retry in (False, True):
        text = invoke(cmd, timeout, role, payload)
        if text.startswith(("```json\n", "```\n")) and text.endswith("```"):
            text = text.split("\n", 1)[1][:-3]
        try:
            value = json.loads(text)
        except ValueError:
            value = None
        if isinstance(value, dict):
            return value
        if retry:
            raise Rejected(f"{role} 两次未返回有效 JSON")
        payload["format_error"] = "上次未输出合法 JSON。请严格按 instruction 的对象格式作答，字符串内换行和双引号必须转义。"


def invoke(cmd, timeout, role, payload):
    env = {key: os.environ[key] for key in ("HOME", "PATH", "LANG", "USER", "CODEX_HOME") if key in os.environ}
    with tempfile.TemporaryDirectory() as empty, tempfile.TemporaryFile() as out:
        try:
            subprocess.run(
                cmd, input=json.dumps(payload, ensure_ascii=False).encode(), stdout=out,
                stderr=subprocess.DEVNULL, env=env, cwd=empty, timeout=timeout, check=True,
            )
        except (OSError, subprocess.SubprocessError):
            raise Rejected(f"{role} 模型调用失败或超时，请检查程序和时限") from None
        if out.tell() > 2 * 1024 * 1024:
            raise Rejected("模型输出超过 2 MiB")
        out.seek(0)
        return out.read().decode().strip()


def materialize(root, files):
    for name, content in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)


def validate_edits(result, allowed):
    files = result.get("files")
    if not isinstance(files, dict) or not files or not files.keys() <= set(allowed):
        raise Rejected("开发者没有交付文件或试图改动未分配的文件")
    if any(not isinstance(text, str) or "\0" in text for text in files.values()):
        raise Rejected("开发结果必须是文本")
    return files


class Team:
    def __init__(self, config, project, directory, state, progress):
        self.config = config
        self.project = project
        self.directory = directory
        self.state = state
        self.progress = progress
        self.timeout = config.get("model_timeout", 180)
        self.agents = config["agents"]
        self.lead = next(iter(self.agents))
        self.context = dict(request=state["prompt"], editable=project.editable,
                            sources=project.read(state["start"], project.editable))
        self.assignments = self.plan()
        self.context["plan"] = [vars(part) for part in self.assignments]

    def plan(self):
        if "planner" not in self.config:
            return [Assignment(self.lead, self.context["request"], self.project.editable)]
        path = self.directory / "plan.json"
        cached = path.exists()
        if cached:
            plan = json.loads(path.read_text())
        else:
            self.progress("拆分开发任务")
            plan = ask(self.config["planner"], self.timeout, "plan", agents=list(self.agents), **self.context)
        tasks = plan.get("tasks")
        if not isinstance(tasks, list) or not 1 <= len(tasks) <= 8:
            raise Rejected("计划必须包含 1 到 8 个子任务")
        assignments = []
        claimed = set()
        for item in tasks:
            part = Assignment(**item)
            if (part.agent not in self.agents or not isinstance(part.task, str)
                    or not names(part.files) or claimed.intersection(part.files)):
                raise Rejected("子任务角色无效或多个开发者修改同一文件")
            claimed.update(part.files)
            assignments.append(part)
        if claimed != set(self.project.editable):
            raise Rejected("计划与授权文件清单不一致")
        if not cached:
            store(path, plan)
        return assignments

    def develop(self, part, tree, saved):
        materialize(tree, self.context["sources"])
        answer = ask(self.agents[part.agent], self.timeout, "develop", **self.context,
                     agent=part.agent, task=part.task, assigned=part.files)
        edits = validate_edits(answer, part.files)
        materialize(tree, edits)
        result = {name: (tree / name).read_text() for name in edits}
        store(saved, result)
        return result

    def implement(self):
        self.progress("开发中 · " + "、".join(p.agent for p in self.assignments))
        files = dict(self.context["sources"])
        with ExitStack() as trees, ThreadPoolExecutor(max_workers=self.config.get("parallel", 2)) as pool:
            workers = []
            for index, part in enumerate(self.assignments):
                saved = self.directory / f"worker-{index}.json"
                if saved.exists():
                    files.update(json.loads(saved.read_text()))
                    continue
                root = self.directory / f"worker-{index}"
                tree = trees.enter_context(self.project.worktree(root, self.state["start"]))
                workers.append(pool.submit(self.develop, part, tree, saved))
            for worker in workers:
                files.update(worker.result())
        return files

    def repair(self, files, feedback):
        context = dict(self.context, sources=files, feedback=feedback,
                       previous_failures=self.state.get("history", []))
        edits = ask(self.agents[self.lead], self.timeout, "repair", agent=self.lead, **context)
        return files | validate_edits(edits, self.project.editable)

    def review(self, files):
        self.progress("构建与测试通过，正在独立审查")
        verdict = ask(self.config["reviewer"], self.timeout, "review",
                      **self.context, proposed=files)
        if type(verdict.get("approved")) is not bool or not isinstance(verdict.get("summary"), str):
            raise Rejected("审查结果缺少明确结论")
        return verdict["approved"], verdict["summary"][:2000]
