import fcntl
import hashlib
import json
import os
from contextlib import contextmanager
from pathlib import Path
import re
import subprocess
import tempfile


class Rejected(Exception):
    pass


def names(values):
    if not isinstance(values, list) or len(values) > 128:
        raise Rejected("项目文件清单无效")
    for path in values:
        if not isinstance(path, str) or not all(
            re.fullmatch(r"[\w+][\w.+-]*", part) for part in path.split("/")
        ):
            raise Rejected("项目文件必须是相对路径，不能含隐藏目录或特殊字符")
    if len(set(values)) != len(values) or any(
        str(parent) in values for name in values for parent in Path(name).parents
    ):
        raise Rejected("项目文件重复或目录冲突")
    return values


def store(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w", delete=False) as f:
        json.dump(data, f, ensure_ascii=False)
    Path(f.name).replace(path)


@contextmanager
def lock(path):
    with path.open("a") as handle:
        try:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Rejected("已有任务正在处理，请稍后重试") from None
        yield


def git(repo, *args, data=None):
    result = subprocess.run(
        ["git", "--literal-pathspecs", "-c", "core.hooksPath=/dev/null", *args],
        cwd=repo, input=data, capture_output=True, timeout=45, check=True,
    )
    return result.stdout.decode()


class Project:
    def __init__(self, config):
        self.repo = Path(config["repo"]).resolve(strict=True)
        self.state = Path(config["state"]).resolve()
        self.branch = config["branch"]
        self.namespace = hashlib.sha256(os.fsencode(self.state)).hexdigest()[:20]
        self.editable = names(config["editable"])
        self.inputs = names(config.get("inputs", []))
        names(self.editable + self.inputs)
        if (not self.editable or self.state.is_relative_to(self.repo)
                or self.repo.is_relative_to(self.state)
                or Path(git(self.repo, "rev-parse", "--show-toplevel").strip()) != self.repo):
            raise Rejected("请配置独立状态目录、Git 项目根目录和可写文件清单")
        self.state.mkdir(mode=0o700, parents=True, exist_ok=True)

    def head(self):
        if git(self.repo, "symbolic-ref", "HEAD").strip() != "refs/heads/" + self.branch:
            raise Rejected("当前分支与配置不一致")
        return git(self.repo, "rev-parse", "HEAD").strip()

    def read(self, revision, paths):
        files = {}
        size = 0
        if not paths:
            return files
        entries = git(self.repo, "ls-tree", "-z", revision, "--", *paths)
        for row in entries.split("\0")[:-1]:
            meta, path = row.split("\t", 1)
            mode, kind, sha = meta.split()
            if kind != "blob" or mode not in ("100644", "100755"):
                raise Rejected("项目清单只能包含普通文件")
            size += int(git(self.repo, "cat-file", "-s", sha))
            if size > 2 * 1024 * 1024:
                raise Rejected("源码清单超过 2 MiB，请缩小范围")
            files[path] = git(self.repo, "cat-file", "blob", sha)
        return files

    def recover(self, directory):
        for root in [directory / "integration", *directory.glob("worker-[0-7]")]:
            if root.exists():
                git(self.repo, "worktree", "remove", "--force", str(root))

    @contextmanager
    def worktree(self, root, base):
        git(self.repo, "worktree", "add", "--detach", "--no-checkout", str(root), base)
        try:
            git(root, "read-tree", base)
            yield root
        finally:
            git(self.repo, "worktree", "remove", "--force", str(root))

    def commit(self, directory, base, files, source):
        with self.worktree(directory / "integration", base) as root:
            for path, content in files.items():
                blob = git(root, "hash-object", "-w", "--stdin", data=content.encode()).strip()
                mode = git(root, "ls-files", "-s", "--", path)[:6] or "100644"
                git(root, "update-index", "--add", "--cacheinfo", mode, blob, path)
            tree = git(root, "write-tree").strip()
            if tree == git(root, "rev-parse", base + "^{tree}").strip():
                raise Rejected("开发结果没有产生代码变更")
            commit = git(root, "commit-tree", tree, "-p", base, "-m", f"完成 Chat 开发任务 #{source}").strip()
            git(root, "update-ref", f"refs/chat-runner/{self.namespace}/{source}", commit)
        return commit

    def merge(self, report):
        with lock(self.state / "merge.lock"):
            head = self.head()
            commit = report["commit"]
            if head == commit:
                return
            if head != report["base"] or git(self.repo, "status", "--porcelain"):
                raise Rejected("分支已变化或工作区不干净，未合并。请基于最新代码重新验收")
            git(self.repo, "merge", "--no-overwrite-ignore", "--ff-only", commit)
