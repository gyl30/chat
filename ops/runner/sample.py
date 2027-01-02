import base64
import json
from pathlib import Path
import sys

from project import git


PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAA"
    "DElEQVR4nGMwDl0HAAH1ATdPjuXaAAAAAElFTkSuQmCC"
)


def sample(home, *, slow=False):
    repo = home / "project"
    repo.mkdir()
    git(repo, "init", "-b", "main")
    git(repo, "config", "user.name", "Runner")
    git(repo, "config", "user.email", "test@example.com")
    (repo / "a.py").write_text("print('old')")
    delay = "import time\ntime.sleep(1.5)\n" if slow else ""
    (repo / "check.py").write_text(
        "assert open('/src/a.py').read().strip() == 'ok', 'expected ok'\n"
        "assert open('/src/b.py').read().strip() == 'second'\n"
        f"{delay}"
        "open('answer','w').write('passed')\n"
        f"open('preview.png','wb').write({PNG!r})\n"
    )
    git(repo, "add", ".")
    git(repo, "commit", "-m", "start")
    cmd = [sys.executable, str(Path(__file__).resolve()), str(home / "calls")]
    return dict(
        repo=str(repo), state=str(home / "state"), branch="main",
        inputs=["check.py"], editable=["a.py", "b.py"], planner=cmd,
        agents={"a": cmd, "b": cmd}, reviewer=cmd, repairs=1,
        build=[["python3", "/src/check.py"]], artifacts=["answer"], preview="preview.png",
    )


def model(request):
    role = request["role"]
    if role == "plan":
        return {"tasks": [
            {"agent": "a", "task": "one", "files": ["a.py"]},
            {"agent": "b", "task": "two", "files": ["b.py"]},
        ]}
    if role == "review":
        return {"approved": True, "summary": "checked"}
    if role == "repair":
        assert "expected ok" in request["feedback"]
        return {"files": {"a.py": "ok"}}
    assert role == "develop"
    if request["agent"] == "a":
        return {"files": {"a.py": "wrong"}}
    return {"files": {"b.py": "second"}}


if __name__ == "__main__":
    task = json.load(sys.stdin)
    with Path(sys.argv[1]).open("a") as log:
        print(task["role"], file=log)
    print(json.dumps(model(task)))
