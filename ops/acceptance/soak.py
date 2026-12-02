"""Prepare and supervise a frozen multi-client Chat acceptance campaign."""

import argparse
from contextlib import closing, contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import sqlite3
import subprocess
import sys
import tempfile
import time

TERMINAL = {"PASSED": 0, "FAILED": 4, "BLOCKED": 5, "ABORTED": 6}
FINAL_BUSINESS = {
    "bookmark", "forward_text", "draft_switch", "poll", "read_latest", "edit", "withdraw",
    "profile_avatar", "bundle_retained_download", "bundle_silo_gc", "same_install_upload_restart",
    "shared_file_search_error_and_retry", "upload_pause_continue", "upload_cancel", "download_cancel_retry",
    "structured_mention", "emoji_reaction", "group_mute_permission", "group_clear", "unread_navigation",
    "search_pagination", "conversation_folder_visibility", "group_leave_rejoin",
}
FINAL_EVIDENCE = ("reconcile.json", "faults.json", "network-observed.json", "network-traffic.json",
                  "final-db.json", "backup.log", "verify-backup.log", "snapshot/chat.sqlite3", "snapshot/database.sha256",
                  "roster.json", "client-instances.json", "resources.jsonl",
                  "backend-logs/server.log", "backend-logs/silo.log")
SOURCE_CHECKSUMS = "archive-source.sha256.json"
STAGE_CHECKSUMS = "evidence.sha256.json"


def name(raw):
    if not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,31}", raw):
        raise argparse.ArgumentTypeError("use 1–32 lowercase ASCII letters, digits or hyphens")
    return raw


def positive(raw):
    value = int(raw)
    if value <= 0:
        raise argparse.ArgumentTypeError("must be positive")
    return value


def read(path):
    return json.loads(path.read_text())


def write(path, data):
    fd, temporary = tempfile.mkstemp(dir=path.parent, prefix=".state-")
    try:
        with os.fdopen(fd, "w") as stream:
            json.dump(data, stream, ensure_ascii=False, indent=2)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
    finally:
        Path(temporary).unlink(missing_ok=True)


@contextmanager
def lock(path):
    with path.open("a") as file:
        fcntl.flock(file, fcntl.LOCK_EX)
        yield


def digest(path):
    with path.open("rb") as stream:
        checksum = hashlib.sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            checksum.update(block)
        return checksum.hexdigest()


def command_env():
    return {key: value for key, value in os.environ.items() if key != "OPENAI_API_KEY"}


def unit_name(stage):
    return f"chat-soak-{hashlib.sha256(os.fsencode(stage)).hexdigest()[:16]}.service"


def unit_status(stage):
    try:
        check = subprocess.run(
            ["systemctl", "--user", "show", unit_name(stage), "-p", "ActiveState", "-p", "MainPID", "-p", "Result"],
            capture_output=True, text=True, timeout=6, env=command_env(), check=True,
        )
    except (subprocess.SubprocessError, OSError):
        return {"ActiveState": "unknown"}
    return dict(line.split("=", 1) for line in check.stdout.splitlines() if "=" in line)


def stage_status(stage):
    state = read(stage / "status.json")
    unit = unit_status(stage)
    state["supervisor"] = {"unit": unit_name(stage), **unit}
    if (state["state"] not in TERMINAL and unit.get("ActiveState") in ("inactive", "failed")
            and time.time() - state["updated_utc"] > 10):
        state.update(state="FAILED", reason="supervisor stopped without publishing a terminal report",
                     evidence_complete=False)
    return state


def show_state(stage):
    print(json.dumps(stage_status(stage), ensure_ascii=False, indent=2))


def passed(stage):
    try:
        result = read(stage / "report.json")
        manifest = stage / "manifest.json"
        return (result.get("state") == "PASSED" and result.get("evidence_complete") is True and not result.get("issues")
                and result.get("stage_sha256") == digest(manifest)
                and result.get("candidate_sha256") == digest(stage.parents[1] / "manifest.json")
                and intact_evidence(stage, read(manifest)["plan"], result))
    except (ValueError, OSError):
        return False


def archive_files(folder):
    return {str(file.relative_to(folder)) for file in folder.rglob("*")
            if file.is_file() and not file.is_symlink() and file != folder / SOURCE_CHECKSUMS}


def evidence_files(stage, plan):
    required = set(FINAL_EVIDENCE)
    for lane, actors in plan["placement"].items():
        guest, profile = lane[:-1], lane[-1]
        if profile != "A":
            required.add(f"network-{guest}-{dict(B=1, C=2, D=3)[profile]}.log")
        for actor in actors:
            required.update(f"node-{guest}/clients/actor{actor:03}/{name}"
                            for name in ("client.log", "events.jsonl", "fixtures.jsonl"))
    roots = ["backend-logs", "snapshot", *(f"node-{guest}" for guest in plan["guests"])]
    required.update(f"{folder}/{SOURCE_CHECKSUMS}" for folder in roots)
    if plan["load"].get("bundle_gc"):
        required.add("silo-object-audit.jsonl")
    missing = sorted(name for name in required if not (stage / name).is_file() or (stage / name).is_symlink())
    if missing:
        raise ValueError(f"missing raw stage evidence: {missing}")

    snapshot = stage / "snapshot/chat.sqlite3"
    with closing(sqlite3.connect(snapshot.resolve().as_uri() + "?mode=ro", uri=True)) as database:
        months = database.execute("SELECT object_key FROM archives WHERE sha256 IS NOT NULL").fetchall()
    monthly = set()
    for (key,) in months:
        if not re.fullmatch(r"[0-9a-f]{32}", key):
            raise ValueError(f"invalid backup archive key: {key}")
        monthly.add(f"snapshot/chat.sqlite3.archives/{key}.sqlite3")

    generated = set()
    for folder in roots:
        source = read(stage / folder / SOURCE_CHECKSUMS)
        received = archive_files(stage / folder)
        if not isinstance(source, dict) or set(source) != received:
            raise ValueError(f"incomplete archive evidence: {folder}")
        generated.update(f"{folder}/{name}" for name in received)
    missing = sorted(monthly - generated)
    if missing:
        raise ValueError(f"missing monthly snapshot evidence: {missing}")
    generated.update(path.name for path in stage.glob("live-db-*.json"))
    if plan.get("incremental_reconciliation"):
        required.update(f"live-reconcile-{point:02}.json" for point in range(1, (plan["duration_seconds"] - 1) // 1800 + 1))
        missing = sorted(name for name in required if not (stage / name).is_file())
        if missing:
            raise ValueError(f"missing incremental evidence: {missing}")
    return sorted(required | generated)


def intact_evidence(stage, plan, report):
    manifest = stage / STAGE_CHECKSUMS
    try:
        if report.get("evidence_manifest_sha256") != digest(manifest):
            return False
        expected = read(manifest)
        if not isinstance(expected, dict) or set(expected) != set(evidence_files(stage, plan)):
            return False
        for folder in ("backend-logs", "snapshot", *(f"node-{guest}" for guest in plan["guests"])):
            if any(expected[f"{folder}/{name}"] != sha for name, sha in read(stage / folder / SOURCE_CHECKSUMS).items()):
                return False
        return all(sha == digest(stage / name) for name, sha in expected.items())
    except (ValueError, OSError, sqlite3.Error):
        return False


def final_issues(stage, spec, config, result):
    plan = spec["plan"]
    if plan["duration_seconds"] != 28800:
        return ["not_an_eight_hour_stage"]
    issues = []
    known_defects = stage.parents[1] / "open-defects.json"
    if known_defects.is_file() and read(known_defects):
        issues.append("unresolved_product_defects")
    after = spec["invocation"]["after"]
    if not after or after != spec["invocation"]["inherit_stage"] or not passed(stage.parent / after):
        issues.append("no_passed_inherited_stage")
    else:
        previous = stage.parent / after
        prior_plan = read(previous / "manifest.json")["plan"]
        prior = read(previous / "report.json")
        timing = {"duration_seconds", "cycles"}
        if (prior_plan["duration_seconds"] < 14400 or prior["actual_min_actor_seconds"] < 14400
                or digest(previous / "report.json") != spec.get("predecessor_sha256")
                or any(prior_plan.get(key) != plan.get(key) for key in (plan.keys() | prior_plan.keys()) - timing)):
            issues.append("inherited_stage_identity_or_duration")
    if (result["state"] != "PASSED" or result.get("evidence_complete") is not True or result.get("issues")
            or result.get("actual_min_actor_seconds", 0) < 28800
            or result.get("candidate_sha256") != digest(stage.parents[1] / "manifest.json")
            or result.get("stage_sha256") != digest(stage / "manifest.json")):
        issues.append("incomplete_or_failed_continuous_run")
    if not intact_evidence(stage, plan, result):
        issues.append("missing_or_changed_final_evidence")
    guests = {lane[:-1] for lane in plan["placement"]}
    hosts = {config["site"]["nodes"][guest]["physical_host"] for guest in guests}
    host_scope = "single-host" if len(hosts) == 1 else "multi-host"
    actors = result.get("actors", {})
    placement = {str(actor): f"{lane[:-1]}-{lane[-1]}" for lane, assigned in plan["placement"].items() for actor in assigned}
    if (len(guests) < 2 or guests != set(result.get("guests", [])) or hosts != set(result.get("hosts", []))
            or host_scope != result.get("host_scope") or host_scope != plan["host_scope"] or plan["actual_clients"] < 30
            or plan["app_types"] != result.get("platforms")
            or len(placement) != plan["actual_clients"] or actors.keys() != placement.keys()
            or any(actors[actor]["host"] != lane or
                   (actors[actor]["reads"], actors[actor]["writes"]) != (plan["cycles"],) * 2
                   for actor, lane in placement.items() if actor in actors)):
        issues.append("host_or_client_coverage")
    reconciled = result.get("reconciliation", {})
    counts = reconciled.get("interactions", {})
    if (reconciled.get("issues") != [] or reconciled.get("insufficient_model_evidence") != []
            or reconciled.get("committed") != len(placement) * plan["cycles"]
            or reconciled.get("intents") != reconciled.get("committed")
            or not all(counts.get(key, 0) > 0 for key in FINAL_BUSINESS)
            or not result.get("searches")):
        issues.append("reconciliation_or_business_coverage")
    faults = result.get("network", [])
    required_modes = {(mode, seconds) for mode in ("offline", "down-only") for seconds in (5, 30, 120)}
    lanes = {f"{lane[:-1]}:{dict(B=1, C=2, D=3)[lane[-1]]}" for lane in plan["placement"] if lane[-1] != "A"}
    traffic = result.get("network_traffic", {})
    if ({(fault["mode"], fault["duration"]) for fault in faults} != required_modes
            or {f"{fault['node']}:{fault['lane']}" for fault in faults} != lanes
            or any(not all(plan["placement"].get(guest + profile) for profile in "ABCD") for guest in guests)
            or traffic.keys() != lanes
            or any(not all(counts.get(flow, 0) > 0 for flow in ("chat_up", "chat_down", "silo_up", "silo_down"))
                   for counts in traffic.values())
            or any(abs(fault["actual_delay"]) > 1 or abs(fault["actual_duration"] - fault["duration"]) > 1.5
                   for fault in faults)):
        issues.append("network_coverage")
    regressions = config.get("regressions", {})
    qualification = regressions.get("qualification", {})
    binaries = qualification.get("artifacts", {})
    files = config["files"]
    if (qualification.get("head") != config["base_head"] or not qualification.get("logs")
            or not all(files.get(key) for key in ("bin/server", "bin/client", "bin/qt_probe"))
            or binaries.get("release/server") != files.get("bin/server")
            or binaries.get("release/qt/client") != files.get("bin/client")
            or binaries.get("release/libsdk.a") != config["sdk_sha256"]
            or regressions.get("rebuilt_probe", {}).get("artifact_sha256") != files.get("bin/qt_probe")
            or not regressions.get("silo_audit")
            or result.get("verified_runtime_sha256") != config["runtime_sha256"]):
        issues.append("build_regression_or_deployment_identity")
    return issues


def prepare(args, candidate):
    import soak_site

    root = candidate.parent
    with lock(root / ".lock"):
        if candidate.exists():
            raise ValueError("candidate already exists; do not replace frozen inputs")
        candidate.mkdir(mode=0o700)
        try:
            details = soak_site.prepare(args, candidate, root / "site.json")
            manifest = dict(candidate=args.candidate, seed=args.seed, max_clients=args.max_clients, **details)
            write(candidate / "manifest.json", manifest)
        except Exception as error:
            write(candidate / "prepare-failure.json", {"state": "BLOCKED", "reason": str(error)})
            raise
        script = root / "session.sh"
        entry = shlex.quote(str(Path(__file__).resolve()))
        script.write_text(f"export CHAT_SOAK_ROOT={shlex.quote(str(root))}\n"
                          f"unset PYTHONOPTIMIZE\numask 077\n"
                          f'soak() {{ env -u OPENAI_API_KEY python3 {entry} --run-dir "$CHAT_SOAK_ROOT" "$@"; }}\n')
        print(f"source {shlex.quote(str(script))}")
        print(candidate / "manifest.json")


def run(args, candidate, stage):
    import soak_site

    configured = read(candidate / "manifest.json")
    invocation = {key: getattr(args, key) for key in
                  ("after", "inherit_stage", "duration_seconds", "max_clients", "network_profile")}
    (candidate / "stages").mkdir(exist_ok=True)
    with lock(candidate.parent / ".lock"):
        if stage.exists():
            if read(stage / "manifest.json")["invocation"] != invocation:
                raise ValueError("this stage name is already frozen with different arguments")
            show_state(stage)
            return 0
        if args.after and not passed(stage.parent / args.after):
            raise ValueError("--after requires a passed stage from the same candidate")
        if not args.after and args.duration_seconds >= 1800:
            raise ValueError("a stage of 30 minutes or longer requires a passed --after stage")
        if args.inherit_stage:
            if args.max_clients is not None or args.network_profile is not None or not passed(stage.parent / args.inherit_stage):
                raise ValueError("--inherit-stage requires a passed stage and replaces explicit scale/profile")
            inherited = read(stage.parent / args.inherit_stage / "manifest.json")["plan"]
        else:
            inherited = None
            if args.max_clients is None or args.network_profile is None:
                raise ValueError("specify --max-clients and --network-profile, or --inherit-stage")
        if args.duration_seconds >= 14400 and (not inherited or args.after != args.inherit_stage):
            raise ValueError("long stages require --after and --inherit-stage pointing to the same passed stage")
        if args.duration_seconds == 28800:
            previous = read(stage.parent / args.after / "manifest.json")
            if previous["invocation"]["duration_seconds"] < 14400:
                raise ValueError("the final window requires a passed inherited stage of at least four hours")
        for running in candidate.parent.glob("*/stages/*/status.json"):
            if read(running)["state"] not in TERMINAL:
                raise ValueError(f"another stage is not terminal or still needs recovery: {running.parent}")
        plan = soak_site.plan(configured, invocation, inherited)
        stage.mkdir(mode=0o700)
        write(stage / "manifest.json", dict(candidate=args.candidate, stage=args.stage, invocation=invocation,
                                            candidate_sha256=digest(candidate / "manifest.json"), plan=plan,
                                            predecessor_sha256=digest(stage.parent / args.after / "report.json") if args.after else None))
        write(stage / "status.json", dict(state="PREPARING", stage=args.stage, actual_clients=plan["actual_clients"],
                                          elapsed_seconds=0, updated_utc=time.time()))
        try:
            worker = candidate / "frozen" / "soak_supervisor.py"
            subprocess.run(["systemd-run", "--user", "--quiet", f"--unit={unit_name(stage)}",
                            "--property=UMask=0077", "--property=UnsetEnvironment=OPENAI_API_KEY",
                            f"--property=RuntimeMaxSec={args.duration_seconds + 1200}",
                            f"--property=StandardOutput=append:{stage / 'supervisor.log'}",
                            "--property=StandardError=inherit", sys.executable, "-B", str(worker), str(stage)],
                           check=True, timeout=15, env=command_env())
            if unit_status(stage).get("ActiveState") not in ("active", "activating") and not (stage / "report.json").exists():
                raise ValueError("supervisor did not remain active; check supervisor.log")
        except (ValueError, subprocess.SubprocessError, OSError) as error:
            if not (stage / "report.json").exists():
                failure = dict(read(stage / "status.json"), state="BLOCKED", reason=str(error))
                write(stage / "report.json", failure)
                write(stage / "status.json", failure)
            raise
    show_state(stage)
    if args.detach:
        return 0
    while not (stage / "report.json").is_file():
        time.sleep(2)
        if unit_status(stage).get("ActiveState") not in ("active", "activating") and not (stage / "report.json").is_file():
            return TERMINAL["FAILED"]
    return TERMINAL[read(stage / "report.json")["state"]]


def report(args, candidate, stage):
    if args.final:
        config = read(candidate / "manifest.json")
        candidates = [path for path in sorted((candidate / "stages").glob("*/report.json"))
                      if (result := read(path)).get("final_pass") is True
                      and not final_issues(path.parent, read(path.parent / "manifest.json"), config, result)]
        if not candidates:
            print(json.dumps({"state": "INCONCLUSIVE", "reason": "no verified 28800-second multi-Guest final stage"}))
            return 5 if args.require_pass else 0
        stage = candidates[-1].parent
    evidence = stage / "report.json"
    result = read(evidence) if evidence.exists() else stage_status(stage)
    if not args.final and result.get("final_pass") is True:
        result["final_limitations"] = final_issues(
            stage, read(stage / "manifest.json"), read(candidate / "manifest.json"), result)
        result["final_pass"] = not result["final_limitations"]
    print(json.dumps(result, ensure_ascii=False, indent=2))
    if args.require_pass and result["state"] == "PASSED" and not args.final:
        if result.get("final_limitations") != ["not_an_eight_hour_stage"]:
            return 0 if result.get("final_pass") is True else 5
        return 0 if passed(stage) else 5
    return TERMINAL.get(result["state"], 3) if args.require_pass else 0


def parser():
    cli = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    cli.add_argument("--run-dir", type=Path, required=True)
    commands = cli.add_subparsers(dest="action", required=True)
    for action in ("prepare", "run", "status", "stop", "report"):
        sub = commands.add_parser(action, allow_abbrev=False)
        sub.add_argument("--candidate", type=name, required=True)
        if action == "prepare":
            sub.add_argument("--max-clients", type=positive, required=True)
            sub.add_argument("--seed", type=int, required=True)
            sub.add_argument("--full-regression", action="store_true")
            sub.add_argument("--build-probe", action="store_true", help="build and qualify the frozen acceptance-only probe")
            sub.add_argument("--qualified-ui", type=Path, help="evidence for the separately qualified window-sizing Release build")
            sub.add_argument("--qualified-server", type=Path, help="evidence for the separately qualified attachment repair Release build")
            sub.add_argument("--silo-audit", action="store_true", help="freeze the qualified read-only S3 audit dependencies")
        elif action == "report":
            choice = sub.add_mutually_exclusive_group(required=True)
            choice.add_argument("--stage", type=name)
            choice.add_argument("--final", action="store_true")
            sub.add_argument("--require-pass", action="store_true")
        else:
            sub.add_argument("--stage", type=name, required=True)
            if action == "run":
                sub.add_argument("--after", type=name)
                sub.add_argument("--inherit-stage", type=name)
                sub.add_argument("--duration-seconds", type=positive, required=True)
                sub.add_argument("--max-clients", type=positive)
                sub.add_argument("--network-profile", choices=("smoke", "mixed", "mixed-jitter", "mixed-profile-avatar", "mixed-mutations", "mixed-bundle", "mixed-bundle-gc", "mixed-transfer", "mixed-signals", "mixed-group", "mixed-unread", "mixed-rejoin", "client-performance"))
                sub.add_argument("--detach", action="store_true")
            elif action == "status":
                sub.add_argument("--json", action="store_true")
            else:
                sub.add_argument("--reason", required=True)
    return cli


def main():
    cli = parser()
    args = cli.parse_args()
    if getattr(args, "max_clients", None) and args.max_clients > 200:
        cli.error("at most 200 clients may be planned")
    if getattr(args, "duration_seconds", 0) > 28800:
        cli.error("maximum window is 28800 seconds")
    os.umask(0o077)
    root = args.run_dir.resolve()
    candidate = root / args.candidate
    stage = candidate / "stages" / (getattr(args, "stage", None) or "unused")
    try:
        if args.action == "prepare":
            prepare(args, candidate)
        elif args.action == "run":
            return run(args, candidate, stage)
        elif args.action == "status":
            show_state(stage)
        elif args.action == "report":
            return report(args, candidate, stage)
        else:
            with lock(root / ".lock"):
                if read(stage / "status.json")["state"] not in TERMINAL:
                    if not (stage / "stop.json").exists():
                        write(stage / "stop.json", dict(reason=args.reason, requested_utc=time.time()))
            show_state(stage)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        print(f"{args.action}: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
