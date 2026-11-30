"""Guest deployment and plan construction for the multi-client supervisor."""

import json
from hashlib import sha256
import os
from pathlib import Path
from random import Random
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time

from soak import command_env, digest, read, write
from soak_bundle import BUNDLE_GC_CYCLE, BUNDLE_SLOT
from soak_message_mutations import MUTATION_CYCLES, MUTATION_ROLES
from soak_transfer import DOWNLOAD_RETRY_SECONDS, TRANSFER_ACTOR, TRANSFER_CYCLES
from soak_signals import SIGNAL_CYCLE, SIGNAL_PEER, SIGNAL_WRITER
from soak_group_lifecycle import GROUP_CYCLES, GROUP_ROLES
from soak_unread import UNREAD_CYCLES, UNREAD_ROLES
from soak_rejoin import REJOIN_CYCLES
from soak_release import artifacts, server_artifact
from soak_history import HISTORY_CYCLE

SOURCE = Path(__file__).resolve().parent
REPO = SOURCE.parents[1]


def local(command, *, timeout=20, **kwargs):
    return subprocess.run(command, timeout=timeout, env=command_env(), check=True, **kwargs)


def ssh(node, *command, regular_input=None, timeout=20):
    return local([node["ssh"], shlex.join(map(str, command))], timeout=timeout,
                 input=regular_input, stdout=subprocess.PIPE).stdout


def root_ssh(node, *command, timeout=20):
    with Path(node["sudo_input"]).open("rb") as password:
        return local([node["ssh"], shlex.join(map(str, ("sudo", "-k", "-S", "-p", "", *command)))],
                     timeout=timeout, stdin=password, stdout=subprocess.PIPE).stdout


def deploy(node, destination, source, names):
    ssh(node, "install", "-d", "-m", "700", destination)
    with tempfile.TemporaryFile() as bundle:
        with tarfile.open(fileobj=bundle, mode="w") as tar:
            for name in names:
                tar.add(source / name, arcname=name)
        bundle.seek(0)
        local([node["ssh"], shlex.join(["tar", "-xf", "-", "-C", destination])],
              stdin=bundle, timeout=90, stdout=subprocess.DEVNULL)


def proof(unit, log):
    result = local(["systemctl", "--user", "show", unit, "-p", "ActiveState", "-p", "Result", "-p", "ExecMainStatus"],
                   capture_output=True, text=True).stdout
    if not {"ActiveState=inactive", "Result=success", "ExecMainStatus=0"}.issubset(result.splitlines()):
        raise ValueError(f"unverified terminal exit for {unit}")
    return {"unit": unit, "status": result.splitlines(), "sha256": digest(log)}


def inventory(site):
    checked = {}
    for label, node in site["nodes"].items():
        try:
            found = ssh(node, "/bin/bash", "-ec", "hostname; date +%s; df -PB1 \"$HOME\" | tail -1; "
                        "df -Pi \"$HOME\" | tail -1; grep '^MemAvailable:' /proc/meminfo; "
                        "systemd-detect-virt; loginctl show-user tester -p Linger --value").decode().splitlines()
            if found[0] != node["hostname"] or found[-1] != "yes" or found[-2] != "kvm":
                raise ValueError(f"unexpected Guest identity/KVM/linger: {found[0]}, {found[-2:]}")
            if abs(int(found[1]) - time.time()) >= 2:
                raise ValueError("Guest UTC differs from controller by at least two seconds")
            bytes_available = int(found[2].split()[3])
            memory_bytes = int(found[4].split()[1]) * 1024
            if bytes_available < 5 * (1024**3) or memory_bytes < 1024**3:
                raise ValueError("Guest below the minimum memory or storage guard")
            checked[label] = dict(state="PASS", hostname=found[0], bytes_available=bytes_available,
                                  inodes_available=int(found[3].split()[3]), memory_available=memory_bytes,
                                  physical_host=node["physical_host"])
        except (ValueError, IndexError, subprocess.SubprocessError, OSError) as error:
            checked[label] = dict(state="BLOCKED", reason=str(error))
    return checked


def qualify_probe(candidate, build, site):
    frozen = candidate / "frozen"
    kit = Path(site["local_pydeps"]).parent
    with tempfile.TemporaryDirectory(prefix="soak-probe-") as directory:
        probe = Path(directory) / "qt_probe"
        with (candidate / "probe-qualification.log").open("wb") as log:
            local([sys.executable, frozen / "build_probe.py", build, probe],
                  stdout=log, stderr=subprocess.STDOUT, timeout=240)
            env = dict(command_env(), CHAT_TEST_SERVER=str(candidate / "bin/server"), PYTHONPATH=site["local_pydeps"],
                       QT_PLUGIN_PATH=str(kit / "plugins"), LD_LIBRARY_PATH=str(kit / "lib"), PYTHONDONTWRITEBYTECODE="1",
                       PATH=f"{kit}:{command_env()['PATH']}")
            env.pop("PYTHONOPTIMIZE", None)
            for check in ("soak_message_mutations_check.py", "soak_signals_check.py", "soak_rejoin_check.py",
                          "soak_unread_check.py", "soak_transfer_restart_check.py"):
                subprocess.run(["dbus-run-session", "--", sys.executable, frozen / check, probe],
                               env=env, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=100)
        shutil.copy2(probe, candidate / "bin/qt_probe")
    return {"source_sha256": digest(frozen / "qt_probe.cpp"), "artifact_sha256": digest(candidate / "bin/qt_probe"),
            "test_log_sha256": digest(candidate / "probe-qualification.log")}


def remote_candidate(work_root, candidate, head, patch, files):
    identity = json.dumps([str(candidate.resolve()), head, patch, files], sort_keys=True, separators=(",", ":"))
    return f"{work_root}/pi-soak-{candidate.name}-{sha256(identity.encode()).hexdigest()[:24]}"


def runtime_digest(node):
    listing = ssh(node, "/bin/bash", "-euc", """set -o pipefail
cd "$1"
find -L silo lib plugins pydeps -name __pycache__ -prune -o -type f -print0 |
    LC_ALL=C sort -z | xargs -0 sha256sum
""", "runtime", node["kit"], timeout=60)
    return sha256(listing).hexdigest()


def prepare(args, candidate, configuration):
    site = read(configuration)
    evidence = Path(site["qualified_artifacts"])
    receipts = {}
    if args.full_regression:
        for target, file in (("full-linux", "full-linux.log"), ("debug", "debug-build.log"),
                             ("sdk-consumer", "sdk-consumer.log")):
            receipts[target] = proof(site["regression_units"][target], evidence / file)
        for release_path in ("server", "qt/client", "libsdk.a"):
            if digest(evidence / "full-linux-release" / release_path) != digest(evidence / "release" / release_path):
                raise ValueError(f"full regression Release {release_path} differs from the qualified build")
    sha = local(["git", "-C", REPO, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    if sha != (evidence / "source.txt").read_text().splitlines()[0]:
        raise ValueError("qualified Release artifacts do not correspond to current HEAD")
    dirty_product = local(["git", "-C", REPO, "status", "--porcelain", "--", ".", ":(exclude)ops/acceptance",
                           ":(exclude).idea"], capture_output=True, text=True).stdout
    if args.qualified_ui and (not args.build_probe or args.full_regression):
        raise ValueError("a qualified UI rebuild requires --build-probe and separate regression evidence")
    if args.qualified_server and (not args.build_probe or args.full_regression):
        raise ValueError("a qualified server rebuild requires --build-probe and separate regression evidence")
    server, server_receipt, client_changes = server_artifact(args.qualified_server, REPO, evidence, candidate, dirty_product)
    release, ui_receipt = artifacts(args.qualified_ui, REPO, evidence, candidate, client_changes)
    sdk_sha = digest(release / "libsdk.a")
    if sdk_sha != (evidence / "sdk.sha256").read_text().split()[0]:
        raise ValueError("Release SDK differs from the qualified build")
    product_patches = []
    if ui_receipt:
        receipts["rebuilt_release_ui"] = ui_receipt
        product_patches.append("product.patch")
    if server_receipt:
        receipts["rebuilt_release_server"] = server_receipt
        product_patches.append("server.patch")
    checked = inventory(site)
    write(candidate / "inventory.json", checked)
    if "b" not in checked or checked["b"]["state"] != "PASS":
        raise ValueError("no qualified Guest for the configured backend")
    site["nodes"] = {label: node for label, node in site["nodes"].items() if checked[label]["state"] == "PASS"}
    frozen = candidate / "frozen"
    shutil.copytree(SOURCE, frozen, ignore=shutil.ignore_patterns("__pycache__", "results"))
    shutil.copyfile(REPO / "ops/chat_admin.py", frozen / "chat_admin.py")
    shutil.copyfile(site["backend_driver"], frozen / "soak_stack.py")
    shutil.copyfile(site["audit_driver"], frozen / "soak_db_audit.py")
    if args.silo_audit:
        deps = frozen / "silo-audit-deps"
        deps.mkdir()
        source_deps = Path(site["local_pydeps"])
        for package in ("boto3", "botocore", "dateutil", "jmespath", "s3transfer", "urllib3"):
            shutil.copytree(source_deps / package, deps / package, ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copy2(source_deps / "six.py", deps)
    artifact_dir = candidate / "bin"
    artifact_dir.mkdir()
    for source, target in ((server, "server"), (release / "qt/client", "client"),
                           (evidence / "qt_probe", "qt_probe")):
        shutil.copy2(source, artifact_dir / target)
    shutil.copytree(release / "qt/themes", artifact_dir / "themes")
    patch = local(["git", "-C", REPO, "diff", "--binary", "HEAD", "--", "ops/acceptance"], capture_output=True).stdout
    (candidate / "source.patch").write_bytes(patch)
    qualified_hashes = [line.split()[0] for line in (evidence / "binaries.sha256").read_text().splitlines()]
    if server_receipt:
        qualified_hashes[0] = server_receipt["server_sha256"]
    if ui_receipt:
        qualified_hashes[1] = ui_receipt["client_sha256"]
    if [digest(artifact_dir / name) for name in ("server", "client", "qt_probe")] != qualified_hashes:
        raise ValueError("qualified artifact digest differs")
    if args.build_probe:
        receipts["rebuilt_probe"] = qualify_probe(candidate, release, site)
        if server_receipt and digest(artifact_dir / "qt_probe") != server_receipt["probe_sha256"]:
            raise ValueError("deployment probe differs from the one used with the repaired server")
        if ui_receipt and digest(artifact_dir / "qt_probe") != ui_receipt["probe_sha256"]:
            raise ValueError("deployment probe differs from the one used with the repaired client")
    patch_sha = digest(candidate / "source.patch")
    files = {str(p.relative_to(candidate)): digest(p) for root in (frozen, artifact_dir)
             for p in sorted(root.rglob("*")) if p.is_file()}
    files.update({name: digest(candidate / name) for name in product_patches})
    payload = "".join(f"{sha256}  {name}\n" for name, sha256 in files.items()).encode()
    runtimes = {}
    for label, node in site["nodes"].items():
        runtimes[label] = runtime_digest(node)
        node["candidate"] = remote_candidate(node["work_root"], candidate, sha, patch_sha, files)
        ssh(node, "mkdir", "-m", "700", node["candidate"])
        deploy(node, node["candidate"], candidate, ["frozen", "bin", *product_patches])
        checked_binary = ssh(node, "/bin/bash", "-ec", f"cd {shlex.quote(node['candidate'])}; sha256sum -c -",
                             regular_input=payload, timeout=30)
        (candidate / f"deploy-{label}.log").write_bytes(checked_binary)
        if args.silo_audit and label == "b":
            log = ssh(node, "/usr/bin/env", "-u", "OPENAI_API_KEY", f"PYTHONPATH={node['candidate']}/frozen/silo-audit-deps",
                      "/usr/bin/python3", "-B", "-c", "import boto3; import botocore; print(boto3.__version__, botocore.__version__)")
            (candidate / "silo-audit-qualification.log").write_bytes(log)
            receipts["silo_audit"] = digest(candidate / "silo-audit-qualification.log")
    return dict(base_head=sha, site=site, checked=checked, regressions=receipts,
                patch_sha256=patch_sha, files=files, sdk_sha256=sdk_sha, runtime_sha256=runtimes,
                ssh_hashes={label: digest(Path(node["ssh"])) for label, node in site["nodes"].items()})


def jitter_delays(seed):
    rng = Random(seed)
    ranges = {"B": ((28, 34), (17, 23)), "C": ((80, 95), (40, 62)), "D": ((155, 185), (95, 135))}
    return {lane: {direction: {"delay_ms": rng.randint(*centre), "jitter_ms": rng.randint(*spread)}
                   for direction in ("down", "up")}
            for lane, (centre, spread) in ranges.items()}


def place_clients(lane_order, count, guest_limits=None):
    placement = {lane: [] for lane in lane_order}
    if guest_limits is None:
        for actor in range(count):
            placement[lane_order[actor % len(lane_order)]].append(actor)
        return placement
    if sum(guest_limits.values()) < count:
        raise ValueError("client-performance request exceeds the sum of qualified Guest limits")
    remaining = dict(guest_limits)
    actor = 0
    while actor < count:
        for lane in lane_order:
            guest = lane[0]
            if remaining[guest] and actor < count:
                placement[lane].append(actor)
                remaining[guest] -= 1
                actor += 1
    return placement


def plan(configured, invocation, inherited):
    duration = invocation["duration_seconds"]
    profile = (inherited or invocation)["network_profile"]
    performance = profile == "client-performance"
    rejoin = profile == "mixed-rejoin" or performance
    unread = profile == "mixed-unread" or rejoin
    group_lifecycle = profile == "mixed-group" or unread
    signals = profile == "mixed-signals" or group_lifecycle
    transfer = profile == "mixed-transfer" or signals
    bundle_gc = profile == "mixed-bundle-gc" or transfer
    bundle = profile == "mixed-bundle" or bundle_gc
    mutations = profile == "mixed-mutations" or bundle
    jitter = profile in ("mixed-jitter", "mixed-profile-avatar") or mutations
    mixed = profile != "smoke"
    interval = 60 if jitter else 120
    if duration % interval or (jitter and duration < 600):
        raise ValueError(f"duration must be a whole number of {interval}-second cycles; mixed-jitter needs at least 600 seconds")
    if signals and duration // interval <= SIGNAL_CYCLE:
        raise ValueError("mixed-signals requires at least 14 cycles")
    if bundle_gc and not configured.get("regressions", {}).get("silo_audit"):
        raise ValueError("mixed-bundle-gc requires qualified Silo audit dependencies")
    if mutations and (duration // interval <= max(MUTATION_CYCLES) or not configured.get("regressions", {}).get("rebuilt_probe")):
        raise ValueError("mixed-mutations requires a newly qualified probe and at least 13 cycles")
    guest_limits = configured["site"].get("client_performance_guest_limits") if performance else None
    if guest_limits is not None and (not isinstance(guest_limits, dict)
            or set(guest_limits) != set(configured["site"]["nodes"]) or set(guest_limits) != set("abc")
            or any(type(limit) is not int or limit < 10 for limit in guest_limits.values())):
        raise ValueError("invalid qualified client-performance per-Guest capacity")
    if inherited:
        placement = inherited["placement"]
        count = inherited["actual_clients"]
    else:
        count = min(invocation["max_clients"], configured["max_clients"], configured["site"]["initial_capacity_limit"])
        count -= count % 2
        if (not mixed and count != 4) or (mixed and count < 6):
            raise ValueError("smoke requires four clients; mixed requires an even count of at least six")
        if jitter and not performance and (invocation["max_clients"] != 30 or count != 30):
            raise ValueError("mixed-jitter requires exactly 30 qualified clients")
        if performance and (count < 30 or count != invocation["max_clients"]):
            raise ValueError("client-performance requires the exact qualified scale, at least 30 even clients")
        lane_order = ("aA", "aB", "bA", "cD") if profile == "smoke" else ("aA", "aB", "bA", "bC", "cD", "cA")
        lane_order = tuple(lane for lane in lane_order if lane[0] in configured["site"]["nodes"])
        if mixed and {lane[1] for lane in lane_order} != set("ABCD"):
            raise ValueError("the qualified Guests cannot reproduce all mixed-profile network groups")
        placement = place_clients(lane_order, count, guest_limits)
    seed = configured["seed"]
    if jitter:
        guest_counts = [sum(len(actors) for lane, actors in placement.items() if lane[0] == guest)
                        for guest in "abc"]
        if not performance and guest_counts != [10, 10, 10]:
            raise ValueError("mixed-jitter requires exactly ten clients on each of the three Guests")
        if performance:
            if min(guest_counts) < 10:
                raise ValueError("client-performance requires at least ten clients per qualified Guest")
            if guest_limits is None and max(guest_counts) - min(guest_counts) > 2:
                raise ValueError("client-performance requires balanced placement without individual Guest limits")
            if guest_limits is not None and any(n > guest_limits[key] for key, n in zip("abc", guest_counts)):
                raise ValueError("client-performance placement exceeds qualified Guest capacity")
    option = dict(network_profile=profile, actual_clients=count, placement=placement, seed=seed, interval=interval,
                  cycles=duration // interval, settle=150, duration_seconds=duration,
                  extra_devices=2 if count >= 8 else 0, group_size=8 if count >= 8 else 4,
                  app_types={"wayland_probe": sum(lane.endswith("A") for lane in placement),
                             "offscreen_probe": count - sum(lane.endswith("A") for lane in placement),
                             "formal_release": 0, "standalone_sdk": 0},
                  load={"cycle": "text or attachment, Qt peer model capture, selected replies and searches",
                        "files": True, "separate_portal_acceptance": True,
                        "interactions": mixed,
                        "planned_revisit": "next group cycle reads the preceding direct thread" if mixed else None,
                        "stable_offscreen_interactions": ["bookmark", "local draft and conversation switching",
                                                         "poll and vote", "read watermark", "single text forward"]
                        if mixed else []})
    if performance and configured["site"].get("client_performance_stagger_login", False):
        # Keep the connected workload window unchanged; spread only the arrival of new sessions.
        option["load"]["initial_login"] = {"lead_seconds": 85, "spacing_seconds": 0.30}
    if jitter:
        option["netem_delays_ms"] = jitter_delays(seed)
    if profile == "mixed-profile-avatar" or mutations:
        option["load"]["profile_avatar"] = {"cycle": 6, "writer": 8, "peer": 10}
    if mutations:
        option["load"]["mutations"] = dict(roles=MUTATION_ROLES, cycles={str(k): v for k, v in MUTATION_CYCLES.items()})
    if bundle:
        option["load"]["bundle"] = BUNDLE_SLOT
    if bundle_gc:
        option["load"]["bundle_gc"] = {"cycle": BUNDLE_GC_CYCLE, "head_period_seconds": 45}
    if transfer:
        if TRANSFER_ACTOR not in placement.get("cD", ()):
            raise ValueError("transfer slot requires the qualified D lane")
        option["load"]["transfer"] = {"actor": TRANSFER_ACTOR, "cycles": {str(k): v for k, v in TRANSFER_CYCLES.items()},
                                      "download_retry_seconds": DOWNLOAD_RETRY_SECONDS}
    if signals:
        option["load"]["signals"] = {"cycle": SIGNAL_CYCLE, "writer": SIGNAL_WRITER, "peer": SIGNAL_PEER}
    if group_lifecycle:
        option["load"]["group_lifecycle"] = {"roles": GROUP_ROLES, "cycles": {str(k): v for k, v in GROUP_CYCLES.items()}}
    if unread:
        option["load"]["unread_navigation"] = {"roles": UNREAD_ROLES, "cycles": {str(k): v for k, v in UNREAD_CYCLES.items()}}
        if rejoin:
            if duration // interval <= HISTORY_CYCLE:
                raise ValueError("shared file query workload requires enough cycles")
            option["load"]["restart_paused_upload"] = True
            option["load"]["shared_file_search"] = {"actor": TRANSFER_ACTOR, "cycle": HISTORY_CYCLE, "fault": "one scoped synthetic RPC response"}
    if rejoin:
        member_guest = next(lane[0] for lane, actors in placement.items() if GROUP_ROLES["member"] in actors)
        option["load"]["group_rejoin"] = {"roles": GROUP_ROLES, "member_guest": member_guest,
                                          "cycles": {str(k): v for k, v in REJOIN_CYCLES.items()}}
    if not inherited and count < invocation["max_clients"]:
        option["scale_reason"] = "limited by qualified-capacity/candidate ceilings and even account pairing"
    option["physical_hosts"] = sorted({configured["site"]["nodes"][lane[0]]["physical_host"] for lane in placement})
    inherited_keys = ("placement", "physical_hosts", "actual_clients", "network_profile", "seed", "interval", "settle", "load")
    if jitter:
        inherited_keys += ("netem_delays_ms",)
    if inherited and any(option[key] != inherited.get(key) for key in inherited_keys):
        raise ValueError("inherited coverage and conditions cannot be reproduced")
    return option
