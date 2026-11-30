"""Short checks for candidate provenance, exclusive deployment and fault scheduling."""

import ast
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

import soak
import soak_release
import soak_site
from soak_supervisor import Stage


def git(repo, *command):
    return subprocess.check_output(["git", "-C", repo, *command], stderr=subprocess.DEVNULL)


def rejected(action, reason):
    try:
        action()
    except (ValueError, FileExistsError) as error:
        assert reason in str(error), error
    else:
        raise AssertionError(reason)


def ui_receipt(root, check, baseline):
    root.mkdir()
    repo = root / "repo"
    repo.mkdir()
    git(repo, "init", "-q")
    git(repo, "config", "user.name", "Chat acceptance")
    git(repo, "config", "user.email", "acceptance@example.invalid")
    source = repo / "qt/src/main_window.cpp"
    source.parent.mkdir(parents=True)
    source.write_text("int window_height = 480;\n")
    git(repo, "add", "qt")
    git(repo, "commit", "-qm", "base")
    receipt = root / "receipt"
    binary = receipt / "release/qt/client"
    binary.parent.mkdir(parents=True)
    binary.write_bytes(b"qualified Release client")
    source.write_text("int window_height = 440;\n")
    (receipt / "product-base.txt").write_bytes(git(repo, "rev-parse", "HEAD"))
    (receipt / "product.patch").write_bytes(git(repo, "diff", "--binary", "HEAD", "--", str(source.relative_to(repo))))
    (receipt / "client.sha256").write_text(soak.digest(binary))
    (receipt / "qt_probe").write_bytes(b"qualified probe")
    (receipt / "probe.sha256").write_text(soak.digest(receipt / "qt_probe"))
    (receipt / "fit-03").mkdir()
    for name in ("local", "guest"):
        (receipt / f"fit-03/{name}-artifact.log").write_text(soak.digest(binary))
    (receipt / "fit-03/verify-send.log").write_text("PASS one exact UI-submitted message\n")
    (receipt / "rebuilt-exit-status").write_text("".join(f"{name} 0\n" for name in sorted(soak_release.UI_REGRESSIONS)))
    for name in ("configure.log", "build-fit-02.log", *(f"rebuilt-{n}.log" for n in soak_release.UI_REGRESSIONS)):
        (receipt / name).write_text("synthetic qualification evidence\n")
    target = root / "candidate"
    target.mkdir()

    def load():
        return check(receipt, repo, target, target, " M qt/src/main_window.cpp")

    assert load()[0] == receipt / "release"
    if not baseline:
        source.write_text("int window_height = 400;\n")
        rejected(load, "exact window patch")
        source.write_text("int window_height = 440;\n")
        binary.write_bytes(b"different client")
        rejected(load, "build digest")
        binary.write_bytes(b"qualified Release client")
    git(repo, "commit", "--allow-empty", "-qm", "different HEAD, identical patch")
    if baseline:
        assert load()[0] == receipt / "release"
        print("RED prior qualification accepted old UI after HEAD changed")
    else:
        rejected(load, "base and exact window patch")
        print("PASS UI accepts only the tested HEAD, exact patch and tested binary")


def deployment(root):
    candidate_a, candidate_b = (root / campaign / "c01" for campaign in ("a", "b"))
    payload = {"bin/server": "s", "bin/client": "c", "frozen/soak.py": "p"}
    work = root / "guest"
    work.mkdir()
    first = Path(soak_site.remote_candidate(work, candidate_a, "head-1", "empty", payload))
    other_head = soak_site.remote_candidate(work, candidate_a, "head-2", "empty", payload)
    other_run = Path(soak_site.remote_candidate(work, candidate_b, "head-1", "empty", payload))
    assert len({str(first), str(other_run), other_head}) == 3
    first.mkdir()
    (first / "evidence").write_text("frozen")
    other_run.mkdir()
    retry = Path(soak_site.remote_candidate(work, candidate_a, "head-1", "empty", payload))
    rejected(retry.mkdir, "File exists")
    assert (first / "evidence").read_text() == "frozen"

    candidate_a.mkdir(parents=True)
    stage = candidate_a / "stages/short"
    stage.mkdir(parents=True)
    options = dict(after=None, inherit_stage=None, duration_seconds=120, max_clients=4, network_profile="smoke")
    (stage / "manifest.json").write_text(json.dumps({"invocation": options}))
    (candidate_a / "manifest.json").write_text("{}")
    with patch.object(soak, "show_state") as show, patch.object(soak.subprocess, "run") as launch:
        assert soak.run(SimpleNamespace(**options, direct_performance=False), candidate_a, stage) == 0
        show.assert_called_once_with(stage)
        launch.assert_not_called()
    assert json.loads((stage / "manifest.json").read_text())["invocation"] == options
    print("PASS same candidate names isolated across runs and HEADs; retry cannot replace evidence or launch twice")

    kit = root / "kit"
    for directory in ("lib", "plugins", "pydeps"):
        (kit / directory).mkdir(parents=True, exist_ok=True)
    (kit / "silo").write_bytes(b"silo")
    (kit / "lib" / "qt.so").write_bytes(b"qt")
    with patch.object(soak_site, "ssh", side_effect=lambda _node, *args, **_options:
                      subprocess.check_output(args, stderr=subprocess.DEVNULL)):
        original = soak_site.runtime_digest({"kit": str(kit)})
        (kit / "lib" / "qt.so").write_bytes(b"different")
        assert soak_site.runtime_digest({"kit": str(kit)}) != original
    print("PASS runtime digest detects a changed Guest library")


def prior_deployment(root, source):
    tree = ast.parse(source.read_text())
    assignment = next(node for node in ast.walk(tree) if isinstance(node, ast.Assign)
                      and ast.unparse(node.targets[0]) == "node['candidate']")
    expression = compile(ast.Expression(assignment.value), str(source), "eval")
    roots = [eval(expression, {"node": {"work_root": str(root)}, "candidate": root / run / "c01", "tag": "empty", "sha": head})
             for run, head in (("run-1", "first-head"), ("run-2", "other-head"))]
    assert roots[0] == roots[1], roots
    print("RED prior remote directory collides for different runs and HEADs")


def short_network_plan(root):
    stage = Stage.__new__(Stage)
    stage.path = root
    stage.plan = {"network_profile": "smoke", "duration_seconds": 120}
    stage.networks = [("a", "1", "B")]
    stage.faults = []
    with patch.object(stage, "control") as control:
        stage.schedule_faults(1000)
        control.assert_called_once_with("a", "1", "calendar", 1, 1053, "offline", 5, "B")
    assert all(event["utc"] + event["duration"] < 1120 for event in stage.faults)
    print("PASS short smoke schedules a real fault and its restoration inside the load window")


def main():
    with tempfile.TemporaryDirectory() as path:
        root = Path(path)
        if len(sys.argv) > 1:
            source = Path(sys.argv[1])
            baseline = {"__file__": str(source), "__name__": "baseline_soak_release"}
            exec(compile(source.read_bytes(), str(source), "exec"), baseline)
            ui_receipt(root / "ui", baseline["artifacts"], True)
            prior_deployment(root, Path(sys.argv[2]))
            return
        ui_receipt(root / "ui", soak_release.artifacts, False)
        deployment(root)
        short_network_plan(root)


if __name__ == "__main__":
    main()
