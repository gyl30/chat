"""Short checks for candidate provenance, exclusive deployment and fault scheduling."""

import ast
from copy import deepcopy
from datetime import datetime, timezone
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


def long_network_plan(root):
    stage = Stage.__new__(Stage)
    stage.path = root
    stage.plan = {"network_profile": "mixed-rejoin", "duration_seconds": 3600, "interval": 60,
                  "actual_clients": 30, "netem_delays_ms": {"B": {}}}
    stage.networks = [("a", "1", "B"), ("b", "2", "C"), ("c", "3", "D")]
    stage.faults = []
    with patch.object(stage, "control") as control:
        stage.schedule_faults(1000)
        assert control.call_count == 6
    assert {(event["mode"], event["duration"]) for event in stage.faults} == {
        (mode, seconds) for mode in ("offline", "down-only") for seconds in (5, 30, 120)}
    for first, second in zip(stage.faults, stage.faults[1:]):
        assert first["lane"] != second["lane"] and first["utc"] + first["duration"] + 60 < second["utc"]
    for node, lane, profile in stage.networks:
        with (root / f"network-{node}-{lane}.log").open("w") as log:
            for event in stage.faults:
                if (event["node"], event["lane"]) != (node, lane):
                    continue
                now = event["utc"]
                for instant, phase, data in ((now, "applied", "mode=" + event["mode"]),
                                             (now + event["duration"], "restored", "profile=" + profile)):
                    utc = datetime.fromtimestamp(instant, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f000Z")
                    print(f"{utc} mono={instant} event={phase} lane={lane} id={event['id']} {data}", file=log)
            print("utc mono=5000 event=traffic lane=x chat_up=70 chat_down=80 silo_up=11 silo_down=12", file=log)
    assert len(stage.check_network()) == 6
    path = root / "network-a-1.log"
    baseline = path.read_text()
    path.write_text(baseline.replace("silo_down=12", "silo_down=0"))
    rejected(stage.check_network, "no qualifying lane traffic")
    path.write_text(baseline.replace("event=restored", "event=missing", 1))
    rejected(stage.check_network, "missing fault observation")
    path.write_text(baseline.replace("profile=B", "profile=A", 1))
    rejected(stage.check_network, "unexpected network shaping")
    print("PASS six staggered bidirectional/down-only faults; missing restoration, wrong shaping and no Silo traffic fail")


def final_gate(root):
    nodes = {key: {"physical_host": "host-1" if key == "a" else "host-2"} for key in "abc"}
    config = dict(base_head="head", seed=2026, max_clients=200, site=dict(
        nodes=nodes, initial_capacity_limit=200, client_performance_guest_limits=dict(a=32, b=88, c=80)),
        files={"bin/server": "server", "bin/client": "client", "bin/qt_probe": "probe"},
        sdk_sha256="sdk", runtime_sha256=dict.fromkeys(nodes, "runtime"))
    reg = dict(rebuilt_probe={"artifact_sha256": "probe"}, silo_audit="evidence", qualification={
        "head": "head", "logs": {"full-linux.log": "verified"},
        "artifacts": {"release/server": "server", "release/qt/client": "client", "release/libsdk.a": "sdk"}})
    config["regressions"] = reg
    def plan(count, seconds, profile="mixed-rejoin", inherited=None):
        return soak_site.plan(config, dict(duration_seconds=seconds, network_profile=profile, max_clients=count), inherited)
    short = plan(4, 600, "smoke")
    assert short["actual_clients"] == 4
    origin = plan(30, 3600)
    for profile in ("mixed-rejoin", "client-performance"):
        scaled = plan(200, 3600, profile)
        assert scaled["actual_clients"] == 200
        assert {guest: sum(len(ids) for lane, ids in scaled["placement"].items() if lane[0] == guest)
                for guest in "abc"} == dict(a=32, b=88, c=80)
    rejected(lambda: plan(29, 3600), "exact even scale")
    rejected(lambda: plan(201, 3600), "exact even scale")
    prior, stage = (root / "stages" / name for name in ("four", "eight"))
    prior.mkdir(parents=True)
    stage.mkdir()
    soak.write(root / "manifest.json", config)
    candidate_sha = soak.digest(root / "manifest.json")
    earlier = plan(None, 14400, inherited=origin)
    soak.write(prior / "manifest.json", {"plan": earlier})
    for folder in (prior, stage):
        for name in soak.FINAL_EVIDENCE:
            path = folder / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("fixture evidence " + name)
    proof = dict(state="PASSED", evidence_complete=True, issues=[], candidate_sha256=candidate_sha,
                 stage_sha256=soak.digest(prior / "manifest.json"), actual_min_actor_seconds=14401,
                 evidence_sha256={name: soak.digest(prior / name) for name in soak.FINAL_EVIDENCE})
    soak.write(prior / "report.json", proof)
    final = plan(None, 28800, inherited=earlier)
    spec = dict(plan=final, invocation=dict(after="four", inherit_stage="four"),
                predecessor_sha256=soak.digest(prior / "report.json"))
    soak.write(stage / "manifest.json", spec)
    cycles = final["cycles"]
    result = proof | dict(stage_sha256=soak.digest(stage / "manifest.json"), actual_min_actor_seconds=28801,
                          hosts=final["physical_hosts"], verified_runtime_sha256=config["runtime_sha256"],
                          actors={str(actor): dict(host=f"{lane[0]}-{lane[1]}", reads=cycles, writes=cycles)
                                  for lane, actors in final["placement"].items() for actor in actors},
                          searches=1, reconciliation=dict(intents=30*cycles, committed=30*cycles, issues=[],
                              insufficient_model_evidence=[], interactions=dict.fromkeys(soak.FINAL_BUSINESS, 1)),
                          network_traffic=soak.read(root.parent / "network-traffic.json"),
                          network=[], evidence_sha256={name: soak.digest(stage / name) for name in soak.FINAL_EVIDENCE})
    network = Stage.__new__(Stage)
    network.path = root
    network.plan = final
    network.networks = [("a", "1", "B"), ("b", "2", "C"), ("c", "3", "D")]
    network.faults = []
    with patch.object(network, "control"):
        network.schedule_faults(1000)
    result["network"] = [fault | dict(actual_delay=0, actual_duration=fault["duration"]) for fault in network.faults]
    assert not soak.final_issues(stage, spec, config, result)
    soak.write(root / "open-defects.json", ["unresolved product issue"])
    assert "unresolved_product_defects" in soak.final_issues(stage, spec, config, result)
    (root / "open-defects.json").unlink()
    (stage / "verify-backup.log").write_text("different evidence")
    assert "missing_or_changed_final_evidence" in soak.final_issues(stage, spec, config, result)
    for key, value, issue in (
        ("actual_min_actor_seconds", 28799, "incomplete_or_failed_continuous_run"),
        ("issues", ["unresolved sync"], "incomplete_or_failed_continuous_run"),
        ("candidate_sha256", "different", "incomplete_or_failed_continuous_run"),
        ("hosts", ["host-1"], "host_or_client_coverage"),
        ("actors", {}, "host_or_client_coverage"),
        ("network", result["network"][:3], "network_coverage"),
        ("reconciliation", {}, "reconciliation_or_business_coverage"),
        ("verified_runtime_sha256", {}, "build_regression_or_deployment_identity"),
    ):
        assert issue in soak.final_issues(stage, spec, config, result | {key: value}), key
    single_host = deepcopy(config)
    single_host["site"]["nodes"]["a"]["physical_host"] = "host-2"
    assert "host_or_client_coverage" in soak.final_issues(stage, spec, single_host, result)
    soak.write(prior / "report.json", proof | {"actual_min_actor_seconds": 14399})
    assert "inherited_stage_identity_or_duration" in soak.final_issues(stage, spec, config, result)
    print("PASS constructed eight-hour gate, missing or substituted evidence rejected, 4/30/200-client plans")


def qualification_receipt(root):
    root.mkdir()
    for path in (*soak_site.QUALIFICATION_ARTIFACTS, *soak_site.QUALIFICATION_LOGS):
        file = root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(path)
    receipt = dict(head="qualified", exit_status=dict.fromkeys(soak_site.QUALIFICATION_LOGS, 0),
                   artifacts={path: soak.digest(root / path) for path in soak_site.QUALIFICATION_ARTIFACTS},
                   logs={path: soak.digest(root / path) for path in soak_site.QUALIFICATION_LOGS})
    soak.write(root / "qualification.json", receipt)
    assert soak_site.qualification(root, "qualified") == receipt
    rejected(lambda: soak_site.qualification(root, "other"), "this HEAD")
    (root / "release/server").write_text("another build")
    rejected(lambda: soak_site.qualification(root, "qualified"), "artifacts changed")
    print("PASS successful build and regression evidence bound to HEAD and actual files")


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
        long_network_plan(root)
        final_gate(root / "final")
        qualification_receipt(root / "qualification")


if __name__ == "__main__":
    main()
