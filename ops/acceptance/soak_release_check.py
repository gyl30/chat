import ast
from copy import deepcopy
from datetime import datetime, timezone
from contextlib import closing
import json
import shlex
import sqlite3
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

import soak
import soak_release
import soak_site
from soak_supervisor import COLLECT, LIVE_EVENTS, Stage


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
    stage.networks = [("b", "1", "B"), ("c", "3", "D")]
    stage.faults = []
    with patch.object(stage, "control") as control:
        stage.schedule_faults(1000)
        control.assert_called_once_with("b", "1", "calendar", 1, 1053, "offline", 5, "B")
    assert all(event["utc"] + event["duration"] < 1120 for event in stage.faults)
    print("PASS short smoke schedules a real fault and its restoration inside the load window")


def long_network_plan(root):
    stage = Stage.__new__(Stage)
    stage.path = root
    stage.plan = {"network_profile": "mixed-rejoin", "duration_seconds": 3600, "interval": 60,
                  "actual_clients": 30, "netem_delays_ms": {"B": {}}}
    stage.networks = [("b", "1", "B"), ("c", "1", "B"), ("b", "2", "C"),
                      ("c", "2", "C"), ("b", "3", "D"), ("c", "3", "D")]
    stage.faults = []
    with patch.object(stage, "control") as control:
        stage.schedule_faults(1000)
        assert control.call_count == 6
    assert {(event["mode"], event["duration"]) for event in stage.faults} == {
        (mode, seconds) for mode in ("offline", "down-only") for seconds in (5, 30, 120)}
    for first, second in zip(stage.faults, stage.faults[1:]):
        assert first["node"] != second["node"] and first["utc"] + first["duration"] + 60 < second["utc"]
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
    path = root / "network-b-1.log"
    baseline = path.read_text()
    path.write_text(baseline.replace("silo_down=12", "silo_down=0"))
    rejected(stage.check_network, "no qualifying lane traffic")
    path.write_text(baseline.replace("event=restored", "event=missing", 1))
    rejected(stage.check_network, "missing fault observation")
    path.write_text(baseline.replace("profile=B", "profile=A", 1))
    rejected(stage.check_network, "unexpected network shaping")
    print("PASS six staggered bidirectional/down-only faults; missing restoration, wrong shaping and no Silo traffic fail")


def collect_archive(root):
    source = root / "source"
    source.mkdir()
    inputs = {"client.log": "raw log", "中文 space \\ and\nnewline.log": "other raw log"}
    for name, body in inputs.items():
        (source / name).write_text(body)
    (source / "empty").mkdir()
    stage = Stage.__new__(Stage)
    stage.nodes = {"b": {"ssh": "local test"}}
    stage.status_errors = []

    def local_transport(command, **options):
        subprocess.run(shlex.split(command[1]), check=True, **options)

    with patch("soak_supervisor.local", side_effect=local_transport):
        destination = root / "received"
        stage.archive("b", str(source), destination, ["*.log", "client.log"], required=inputs)
        received = soak.read(destination / soak.SOURCE_CHECKSUMS)
        assert received == {name: soak.digest(source / name) for name in inputs}
        assert received == {name: soak.digest(destination / name) for name in inputs}
        assert not stage.status_errors
        empty = root / "received-empty"
        stage.archive("b", str(source / "empty"), empty, ["*.log"], required=())
        assert soak.read(empty / soak.SOURCE_CHECKSUMS) == {} and not soak.archive_files(empty)
        rejected(lambda: stage.archive("b", str(source), root / "missing", ["*.log"], required=["events.jsonl"]),
                 "missing collected evidence")
        damaged = COLLECT.replace("checksums[relative] = checksum.hexdigest()", "checksums[relative] = '0' * 64")
        with patch("soak_supervisor.COLLECT", damaged):
            rejected(lambda: stage.archive("b", str(source), root / "damaged", ["*.log"], required=inputs),
                     "archive file list or digest mismatch")
        try:
            stage.archive("b", str(source / "absent"), root / "failed", ["*.log"], required=())
        except subprocess.CalledProcessError as error:
            assert error.returncode != 0
        else:
            raise AssertionError("collection of a missing source succeeded")
        assert not any((root / name).exists() for name in ("missing", "damaged", "failed"))
    print("PASS real evidence tar, SHA-256, unusual names, empty collection, and failure without publication")


def live_events(root):
    actor = root / "actor000"
    actor.mkdir(parents=True)
    log = actor / "events.jsonl"
    first = b'{"event":"intent","operation":"sample"}' + bytes([10])
    second = b'{"event":"settled","operation":"sample","row":{"id":100}}' + bytes([10])
    log.write_bytes(first + second[:-1])
    command = [sys.executable, "-c", LIVE_EVENTS, root]

    def collect(offset):
        return json.loads(subprocess.check_output(command, input=json.dumps({"0": offset}).encode()))

    offsets, events = collect(0)
    assert offsets == {"0": len(first)} and [row["event"] for row in events] == ["intent"]
    with log.open("ab") as output:
        output.write(second[-1:])
    offsets, events = collect(offsets["0"])
    assert offsets == {"0": len(first) + len(second)} and [row["event"] for row in events] == ["settled"]
    assert collect(offsets["0"]) == [offsets, []]
    log.write_bytes(first)
    assert subprocess.run(command, input=json.dumps(offsets).encode(), capture_output=True).returncode
    print("PASS incremental event reads ignore unfinished records and detect truncation")


ARCHIVE_KEY = "a" * 32
MONTH_PATH = f"snapshot/chat.sqlite3.archives/{ARCHIVE_KEY}.sqlite3"


def stage_evidence(folder, plan):
    names = set(soak.FINAL_EVIDENCE) | {MONTH_PATH, "backend-logs/server.log.1"}
    for lane, actors in plan["placement"].items():
        guest, profile = lane[:-1], lane[-1]
        if profile != "A":
            names.add(f"network-{guest}-{dict(B=1, C=2, D=3)[profile]}.log")
        names.update(f"node-{guest}/clients/actor{actor:03}/{name}" for actor in actors
                     for name in ("client.log", "events.jsonl", "fixtures.jsonl"))
    if plan.get("incremental_reconciliation"):
        names.update(f"live-reconcile-{point:02}.json" for point in range(1, (plan["duration_seconds"] - 1) // 1800 + 1))
    if plan["load"].get("bundle_gc"):
        names.add("silo-object-audit.jsonl")
    for name in names - {"snapshot/chat.sqlite3"}:
        path = folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("fixture evidence " + name)
    with closing(sqlite3.connect(folder / "snapshot/chat.sqlite3")) as snapshot:
        snapshot.execute("CREATE TABLE archives(object_key TEXT,sha256 TEXT)")
        snapshot.execute("INSERT INTO archives VALUES (?,?)", (ARCHIVE_KEY, soak.digest(folder / MONTH_PATH)))
        snapshot.commit()
    for archive in ("backend-logs", "snapshot", *(f"node-{guest}" for guest in plan["guests"])):
        location = folder / archive
        soak.write(location / soak.SOURCE_CHECKSUMS,
                   {name: soak.digest(location / name) for name in sorted(soak.archive_files(location))})
    manifest = folder / soak.STAGE_CHECKSUMS
    soak.write(manifest, {name: soak.digest(folder / name) for name in soak.evidence_files(folder, plan)})
    return soak.digest(manifest)


def final_gate(root):
    nodes = {key: {"physical_host": "host-1"} for key in ("b", "c")}
    config = dict(base_head="head", seed=2026, max_clients=200, site=dict(
        nodes=nodes, backend_guest="b", initial_capacity_limit=200, guest_client_limits=dict(b=80, c=120)),
        files={"bin/server": "server", "bin/client": "client", "bin/qt_probe": "probe"},
        sdk_sha256="sdk", runtime_sha256=dict.fromkeys(nodes, "runtime"))
    config["regressions"] = dict(rebuilt_probe={"artifact_sha256": "probe"}, silo_audit="evidence", qualification={
        "head": "head", "logs": {"full-linux.log": "verified"},
        "artifacts": {"release/server": "server", "release/qt/client": "client", "release/libsdk.a": "sdk"}})

    def plan(count, seconds, profile="mixed-rejoin", inherited=None, configured=config):
        return soak_site.plan(configured, dict(duration_seconds=seconds, network_profile=profile, max_clients=count), inherited)

    short = plan(4, 600, "smoke")
    assert short["placement"] == {"bA": [0], "cA": [1], "bB": [2], "cD": [3]}
    origin = plan(30, 3600)
    for profile in ("mixed-rejoin", "client-performance"):
        for count, distribution in ((30, (12, 18)), (100, (40, 60)), (200, (80, 120))):
            scaled = plan(count, 3600, profile)
            placement = scaled["placement"]
            assert scaled["actual_clients"] == count and scaled["host_scope"] == "single-host"
            assert scaled["physical_hosts"] == ["host-1"] and scaled["guests"] == ["b", "c"]
            assert sorted(actor for actors in placement.values() for actor in actors) == list(range(count))
            assert all(placement[guest + lane] for guest in nodes for lane in "ABCD")
            assert tuple(sum(len(ids) for lane, ids in placement.items() if lane[:-1] == guest)
                         for guest in nodes) == distribution
            assert scaled["app_types"] == dict(wayland_probe=2, offscreen_probe=count-2, formal_release=0, standalone_sdk=0)
            assert any(lane.endswith("D") and soak_site.TRANSFER_ACTOR in actors for lane, actors in placement.items())
            rejoin = scaled["load"]["group_rejoin"]
            assert any(lane[:-1] == rejoin["member_guest"] and rejoin["roles"]["member"] in actors
                       for lane, actors in placement.items())
    rejected(lambda: plan(29, 3600), "exact even scale")
    rejected(lambda: plan(201, 3600), "exact even scale")
    missing_backend = deepcopy(config)
    del missing_backend["site"]["backend_guest"]
    rejected(lambda: plan(30, 3600, configured=missing_backend), "backend_guest")
    for key, value, message in (
        ("backend_guest", "absent", "backend_guest"),
        ("guest_client_limits", {"b": 80}, "invalid per-Guest capacity"),
        ("initial_capacity_limit", 201, "200-client ceiling"),
    ):
        invalid = deepcopy(config)
        invalid["site"][key] = value
        rejected(lambda: plan(30, 3600, configured=invalid), message)
    other_backend = deepcopy(config)
    other_backend["site"]["backend_guest"] = "c"
    assert plan(4, 600, "smoke", configured=other_backend)["placement"] == {"cA": [0], "bA": [1], "cB": [2], "bD": [3]}

    prior, stage = (root / "stages" / name for name in ("four", "eight"))
    prior.mkdir(parents=True)
    stage.mkdir()
    soak.write(root / "manifest.json", config)
    candidate_sha = soak.digest(root / "manifest.json")
    earlier = plan(None, 14400, inherited=origin)
    soak.write(prior / "manifest.json", {"plan": earlier})
    proof = dict(state="PASSED", evidence_complete=True, issues=[], candidate_sha256=candidate_sha,
                 stage_sha256=soak.digest(prior / "manifest.json"), actual_min_actor_seconds=14401,
                 evidence_manifest_sha256=stage_evidence(prior, earlier))
    soak.write(prior / "report.json", proof)
    final = plan(None, 28800, inherited=earlier)
    assert earlier["placement"] == final["placement"] and earlier["load"] == final["load"]
    spec = dict(plan=final, invocation=dict(after="four", inherit_stage="four"),
                predecessor_sha256=soak.digest(prior / "report.json"))
    soak.write(stage / "manifest.json", spec)
    cycles = final["cycles"]
    lanes = [(guest, number, profile) for profile, number in zip("BCD", "123") for guest in nodes]
    packets = dict(chat_up=70, chat_down=80, silo_up=11, silo_down=12)
    result = proof | dict(stage_sha256=soak.digest(stage / "manifest.json"), actual_min_actor_seconds=28801,
                          hosts=final["physical_hosts"], guests=final["guests"], host_scope="single-host",
                          platforms=final["app_types"], verified_runtime_sha256=config["runtime_sha256"],
                          actors={str(actor): dict(host=f"{lane[:-1]}-{lane[-1]}", reads=cycles, writes=cycles)
                                  for lane, actors in final["placement"].items() for actor in actors},
                          searches=1, reconciliation=dict(intents=30*cycles, committed=30*cycles, issues=[],
                              insufficient_model_evidence=[], interactions=dict.fromkeys(soak.FINAL_BUSINESS, 1)),
                          network_traffic={f"{guest}:{number}": packets for guest, number, _ in lanes},
                          evidence_manifest_sha256=stage_evidence(stage, final))
    network = Stage.__new__(Stage)
    network.path, network.plan, network.networks, network.faults = root, final, lanes, []
    with patch.object(network, "control"):
        network.schedule_faults(1000)
    result["network"] = [fault | dict(actual_delay=0, actual_duration=fault["duration"]) for fault in network.faults]
    assert not soak.final_issues(stage, spec, config, result)
    soak.write(root / "open-defects.json", ["unresolved product issue"])
    assert "unresolved_product_defects" in soak.final_issues(stage, spec, config, result)
    (root / "open-defects.json").unlink()

    missing = {
        "verify-backup.log", "resources.jsonl", "client-instances.json", "roster.json", "live-reconcile-01.json",
        "network-observed.json", "network-b-1.log", MONTH_PATH, "backend-logs/server.log.1",
        *(f"node-b/clients/actor000/{name}" for name in ("events.jsonl", "client.log", "fixtures.jsonl")),
    }
    for name in sorted(missing):
        path = stage / name
        data = path.read_bytes()
        path.unlink()
        assert "missing_or_changed_final_evidence" in soak.final_issues(stage, spec, config, result), name
        path.write_bytes(data)
    raw = stage / "node-b/clients/actor000/events.jsonl"
    original = raw.read_bytes()
    raw.write_bytes(b"different evidence")
    assert "missing_or_changed_final_evidence" in soak.final_issues(stage, spec, config, result)
    raw.write_bytes(original)

    month = stage / MONTH_PATH
    month_data = month.read_bytes()
    month.unlink()
    source_path = stage / "snapshot" / soak.SOURCE_CHECKSUMS
    source_data = source_path.read_bytes()
    source_digest = soak.read(source_path)
    del source_digest[month.relative_to(stage / "snapshot").as_posix()]
    soak.write(source_path, source_digest)
    rejected(lambda: soak.evidence_files(stage, final), "missing monthly snapshot evidence")
    month.write_bytes(month_data)
    source_path.write_bytes(source_data)
    assert soak.intact_evidence(stage, final, result)

    for key, value, issue in (
        ("actual_min_actor_seconds", 28799, "incomplete_or_failed_continuous_run"),
        ("issues", ["unresolved sync"], "incomplete_or_failed_continuous_run"),
        ("candidate_sha256", "different", "incomplete_or_failed_continuous_run"),
        ("hosts", ["host-1", "host-2"], "host_or_client_coverage"),
        ("guests", ["b"], "host_or_client_coverage"),
        ("actors", {key: value for key, value in result["actors"].items() if key != "0"}, "host_or_client_coverage"),
        ("platforms", {}, "host_or_client_coverage"),
        ("network", result["network"][:3], "network_coverage"),
        ("reconciliation", {}, "reconciliation_or_business_coverage"),
        ("verified_runtime_sha256", {}, "build_regression_or_deployment_identity"),
    ):
        assert issue in soak.final_issues(stage, spec, config, result | {key: value}), key
    predecessor_file = prior / "node-b/clients/actor000/events.jsonl"
    previous = predecessor_file.read_bytes()
    predecessor_file.write_bytes(b"corrupted predecessor")
    assert "no_passed_inherited_stage" in soak.final_issues(stage, spec, config, result)
    assert not soak.passed(prior)
    predecessor_file.write_bytes(previous)
    soak.write(prior / "report.json", proof | {"actual_min_actor_seconds": 14399})
    assert "inherited_stage_identity_or_duration" in soak.final_issues(stage, spec, config, result)
    print("PASS single-host dual-Guest 4/30/100/200 plans, inherited stages and strict eight-hour evidence gate")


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
        collect_archive(root)
        live_events(root / "live")
        final_gate(root / "final")
        qualification_receipt(root / "qualification")


if __name__ == "__main__":
    main()
