from datetime import datetime
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shlex
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
from urllib.request import urlopen

from soak import (SOURCE_CHECKSUMS, STAGE_CHECKSUMS, archive_files, command_env, digest,
                  evidence_files, final_issues, read, write)
from soak_models import RECOVERY_MARGIN
from soak_site import deploy, inventory, local, root_ssh, runtime_digest, ssh

SAMPLE = '''import json, os, pathlib, sys, time
root=pathlib.Path(sys.argv[1]); actors={}
space=os.statvfs(root.parent)
memory={line.split()[0]:int(line.split()[1])*1024 for line in pathlib.Path('/proc/meminfo').read_text().splitlines()
        if line.startswith(('MemAvailable:', 'SwapFree:', 'SwapTotal:'))}
swapped=int(next(line.split()[1] for line in pathlib.Path('/proc/vmstat').read_text().splitlines()
                 if line.startswith('pswpout ')))*os.sysconf('SC_PAGE_SIZE')
resources=dict(utc=time.time(), bytes_available=space.f_bavail*space.f_frsize, inodes_available=space.f_favail,
               memory_available=memory['MemAvailable:'], swap_used=memory['SwapTotal:']-memory['SwapFree:'],
               swap_written=swapped, cpu_count=os.cpu_count(), load=pathlib.Path('/proc/loadavg').read_text().split()[:3])
for file in root.glob('actor*/events.jsonl'):
    events={}
    with file.open('rb') as source:
        source.seek(max(0, file.stat().st_size - 65536))
        if source.tell(): source.readline()
        for line in source:
            try: e=json.loads(line)
            except ValueError: continue
            events[e['event']]=e['utc']
    actors[int(file.parent.name[5:])]=events
print(json.dumps(dict(actors=actors, resources=resources)))'''
LIVE_EVENTS = '''import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
offsets = json.load(sys.stdin)
selected = {"intent", "settled", "download", "attachment_deadline", "attachment_identity_changed", "actor_error", "model_health"}
events = []
for actor, offset in offsets.items():
    path = root / f"actor{int(actor):03}" / "events.jsonl"
    with path.open("rb") as source:
        source.seek(0, 2)
        if source.tell() < offset:
            raise ValueError(f"event stream shrank for actor {actor}")
        source.seek(offset)
        while line := source.readline():
            if not line.endswith(bytes([10])):
                break
            row = json.loads(line)
            if row["event"] in selected:
                events.append(row)
            offsets[actor] = source.tell()
print(json.dumps([offsets, events]))'''
HOST_SAMPLE = SAMPLE[:SAMPLE.index("for file in root.glob")] + '''
tmpfs=os.statvfs(root)
resources["tmpfs_available"]=tmpfs.f_bavail*tmpfs.f_frsize
root_disk=os.statvfs("/")
resources["root_available"]=root_disk.f_bavail*root_disk.f_frsize
print(json.dumps(resources))'''
COLLECT = '''import hashlib, io, json, pathlib, sys, tarfile
root = pathlib.Path(sys.argv[1])
manifest_name = sys.argv[2]
if not root.is_dir():
    raise SystemExit(f'missing collection directory: {root}')
files = {str(path.relative_to(root)): path for pattern in sys.argv[3:] for path in root.glob(pattern)
         if path.is_file() and not path.is_symlink()}
if manifest_name in files:
    raise SystemExit(f'reserved evidence name: {manifest_name}')
checksums = {}
with tarfile.open(fileobj=sys.stdout.buffer, mode='w|') as bundle:
    for relative, path in sorted(files.items()):
        checksum = hashlib.sha256()
        with path.open('rb') as source:
            for block in iter(lambda: source.read(1024 * 1024), b''):
                checksum.update(block)
        checksums[relative] = checksum.hexdigest()
        bundle.add(path, arcname=relative)
    manifest = json.dumps(checksums).encode()
    info = tarfile.TarInfo(manifest_name)
    info.size = len(manifest)
    bundle.addfile(info, io.BytesIO(manifest))'''
PROTECTED = re.compile(rb"X-Amz-Signature=|Authorization:|RootPass|SILO_ROOT_PASSWORD", re.I)
STOP_WORKER = '''import os, pathlib, signal, sys
marker, unit = sys.argv[1:]
pid = int(pathlib.Path(marker).read_text())
with os.fdopen(os.pidfd_open(pid), 'rb') as handle:
    membership = pathlib.Path(f'/proc/{pid}/cgroup').read_text()
    if any(unit + '.service' in line.split('/') for line in membership.splitlines()):
        signal.pidfd_send_signal(handle.fileno(), signal.SIGUSR1)
    else:
        raise SystemExit('worker does not belong to this stage unit')'''


class Interrupted(Exception):
    pass


class Stage:
    def __init__(self, path):
        self.path = path
        self.candidate = path.parents[1]
        self.spec = read(path / "manifest.json")
        self.config = read(self.candidate / "manifest.json")
        self.plan = self.spec["plan"]
        self.site = self.config["site"]
        self.nodes = self.site["nodes"]
        self.id = hashlib.sha256(os.fsencode(path)).hexdigest()[:8]
        self.backend_key = self.site["backend_guest"]
        self.backend = self.nodes[self.backend_key]
        self.remotes = {k: f"{node['candidate']}/stage-{self.id}" for k, node in self.nodes.items()}
        self.active = []
        self.networks = []
        self.actors = {}
        self.clocks = None
        self.faults = []
        self.last_audit = -1
        self.last_intents = 0
        self.live_offsets = dict.fromkeys((actor for actors in self.plan["placement"].values() for actor in actors), 0)
        self.live_pending = {}
        self.live_issues = []
        self.silo_object_key = None
        self.silo_object_collected = False
        self.state = read(path / "status.json")
        self.status_errors = []
        self.swap_baselines = {}

    def abort_if_requested(self):
        request = self.path / "stop.json"
        if request.is_file():
            raise Interrupted(read(request)["reason"])

    def update(self, state, **extra):
        self.state.update(state=state, updated_utc=time.time(), **extra)
        write(self.path / "status.json", self.state)

    def verify(self):
        if digest(self.candidate / "manifest.json") != self.spec["candidate_sha256"]:
            raise ValueError("candidate manifest was replaced")
        for name, expected in self.config["files"].items():
            if digest(self.candidate / name) != expected:
                raise ValueError(f"candidate input changed: {name}")
        checked = inventory(self.site)
        if not all(value["state"] == "PASS" for value in checked.values()):
            raise ValueError(f"Guest qualification no longer valid: {checked}")
        self.check_budget()
        for key, node in self.nodes.items():
            if digest(Path(node["ssh"])) != self.config["ssh_hashes"][key]:
                raise ValueError(f"SSH wrapper changed for {key}")
            if runtime_digest(node) != self.config["runtime_sha256"][key]:
                raise ValueError(f"Guest runtime changed for {key}")
            hashes = "".join(f"{sha256}  {file}\n" for file, sha256 in self.config["files"].items())
            ssh(node, "/bin/bash", "-ec", f"cd {shlex.quote(node['candidate'])}; sha256sum -c --status -",
                regular_input=hashes.encode(), timeout=45)

    def check_budget(self):
        guard = self.site["storage_guard"]
        info = local(["ssh", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5", guard["host"],
                      shlex.join(["/usr/bin/python3", "-c", HOST_SAMPLE, guard["mount"]])],
                     capture_output=True, text=True, timeout=10).stdout
        current = json.loads(info)
        self.state["shared_tmpfs_available"] = current["tmpfs_available"]
        self.host_resources = current
        if (current["tmpfs_available"] < guard["min_bytes"] or
                current["root_available"] < guard["min_root_bytes"] or
                current["memory_available"] < guard["min_memory_bytes"]):
            raise ValueError(f"physical host crossed resource guard: {current}")
        self.check_swap("host", current, guard["max_swap_written_bytes"])

    def check_swap(self, key, current, limit):
        baseline = self.swap_baselines.setdefault(key, current["swap_written"])
        if current["swap_written"] - baseline > limit:
            raise ValueError(f"{key} crossed swap growth guard: {current}")

    def unit(self, key, suffix, command, *, namespace=None, environments=()):
        node = self.nodes[key]
        name = f"cs-{self.id}-{suffix}"
        log = f"{self.remotes[key]}/{suffix}.log"
        ssh(node, "touch", log)
        parameters = ["systemd-run", "--quiet", f"--unit={name}", "--property=UMask=0077", "--property=RemainAfterExit=yes",
                      f"--property=RuntimeMaxSec={self.plan['duration_seconds'] + 800}",
                      f"--property=StandardOutput=append:{log}", "--property=StandardError=inherit"]
        if namespace:
            parameters += ["--uid=tester", f"--property=NetworkNamespacePath=/run/netns/{namespace}"]
        else:
            parameters += ["--user"]
        parameters += [f"--setenv={variable}" for variable in environments]
        (root_ssh if namespace else ssh)(node, *parameters, "/usr/bin/env", "-u", "OPENAI_API_KEY", *command)
        self.active.append((key, name, bool(namespace), suffix))
        self.state["units"] = [f"{key}:{name}" for key, name, _, _ in self.active]

    def control(self, key, lane, verb, *args):
        return root_ssh(self.nodes[key], "/bin/bash", f"/run/chat-soak-{self.id}/network.sh",
                        verb, self.id, lane, *args)

    def setup(self):
        self.abort_if_requested()
        self.verify()
        options = self.plan
        active_nodes = options["guests"]
        password_file = self.path / "load.secret"
        with password_file.open("x") as stream:
            stream.write(secrets.token_hex(24) + "\n")
        for key in active_nodes:
            node = self.nodes[key]
            destination = self.remotes[key]
            ssh(node, "mkdir", "-m", "700", destination)
            ssh(node, "/bin/bash", "-ec", f"umask 077; tee {shlex.quote(destination + '/load.secret')} >/dev/null",
                regular_input=password_file.read_bytes())
        backend_dir = self.remotes[self.backend_key]
        candidate = self.backend["candidate"]
        endpoint = self.site["endpoint"]
        self.unit(self.backend_key, "backend", ["/usr/bin/python3", "-u", f"{candidate}/frozen/soak_stack.py", f"{backend_dir}/backend",
                                   self.backend["kit"], "0.0.0.0", endpoint["address"], "--server-binary", f"{candidate}/bin/server",
                                   "--workers", str(2 * options["actual_clients"] + 32), "--chat-port", str(endpoint["chat_port"]),
                                   "--silo-port", str(endpoint["silo_port"])], environments=["CHAT_DIAGNOSTICS=1"])
        url = f"ws://{endpoint['address']}:{endpoint['chat_port']}/ws"
        for _ in range(50):
            self.abort_if_requested()
            try:
                with urlopen(url.replace("ws://", "http://").removesuffix("/ws") + "/health", timeout=1) as response:
                    if response.status == 200:
                        break
            except OSError:
                time.sleep(0.5)
        else:
            raise ValueError("isolated Chat health check did not pass")
        self.status_of(self.active[0], require_running=True)
        ssh(self.backend, "test", "-s", f"{backend_dir}/backend/ready")
        env = dict(command_env(), PYTHONPATH=self.site["local_pydeps"], PYTHONDONTWRITEBYTECODE="1",
                   CHAT_SOAK_PASSWORD_FILE=str(password_file))
        env.pop("PYTHONOPTIMIZE", None)
        seed_command = [sys.executable, str(self.candidate / "frozen/soak_workers.py"), "seed", url,
                        str(self.path / "roster.json"), str(options["actual_clients"]), "--group-size", str(options["group_size"]),
                        "--extra-devices", str(options["extra_devices"])]
        if options["load"].get("group_lifecycle"):
            seed_command.append("--group-lifecycle")
        if options["load"].get("unread_navigation"):
            seed_command.append("--unread-navigation")
        rejoin = options["load"].get("group_rejoin")
        if rejoin:
            seed_command += ["--invite-file", str(self.path / "rejoin-invite.secret")]
        subprocess.run(seed_command, env=env, check=True, timeout=180)
        for key in active_nodes:
            deploy(self.nodes[key], self.remotes[key], self.path, ["roster.json"])
            if rejoin and key == rejoin["member_guest"]:
                deploy(self.nodes[key], self.remotes[key], self.path, ["rejoin-invite.secret"])
        for lane_code in options["placement"]:
            k, profile = lane_code[:-1], lane_code[-1]
            if profile == "A":
                continue
            lane = {"B": "1", "C": "2", "D": "3"}[profile]
            node = self.nodes[k]
            net_dir = f"/run/chat-soak-{self.id}"
            root_ssh(node, "install", "-d", "-m", "700", net_dir)
            root_ssh(node, "install", "-m", "600", f"{node['candidate']}/frozen/soak_network.sh", f"{net_dir}/network.sh")
            self.networks.append((k, lane, profile))
            delay = options.get("netem_delays_ms", {}).get(profile)
            delay_args = [delay[direction][field] for direction in ("down", "up")
                          for field in ("delay_ms", "jitter_ms")] if delay else []
            self.control(k, lane, "setup", profile, options["duration_seconds"] + 700,
                         endpoint["address"], endpoint["chat_port"], endpoint["silo_port"], *delay_args)
        self.abort_if_requested()
        start = int(time.time()) + 100
        self.clocks = (start, time.monotonic() + start - time.time())
        self.schedule_faults(start)
        for key in active_nodes:
            deploy(self.nodes[key], self.remotes[key], self.path, ["faults.json"])
        for lane_code, assigned in options["placement"].items():
            key, profile = lane_code[:-1], lane_code[-1]
            if not assigned:
                continue
            self.abort_if_requested()
            if profile == "A":
                self.launch(key, lane_code + "-native", "wayland", assigned[:1], start, url)
                if len(assigned) > 1:
                    self.launch(key, lane_code + "-qt", "offscreen", assigned[1:], start, url)
            else:
                lane = {"B": "1", "C": "2", "D": "3"}[profile]
                self.launch(key, lane_code + "-qt", "offscreen", assigned, start, url,
                            namespace=f"cs-{self.id}-{lane}")
        self.update("PREPARING", start_utc=start, continuous_seconds=0, network_events=len(self.faults))

    def launch(self, key, suffix, platform, actors, start, url, namespace=None):
        candidate = self.nodes[key]["candidate"]
        kit = self.nodes[key]["kit"]
        root = self.remotes[key]
        command = ["/usr/bin/python3", "-u", f"{candidate}/frozen/soak_workers.py", "run", url, f"{root}/roster.json",
                   f"{candidate}/bin/qt_probe", f"{root}/clients", "--actors", *map(str, actors), "--platform", platform,
                   "--host", f"{key}-{suffix.split('-')[0][-1]}", "--interval", str(self.plan["interval"]), "--cycles", str(self.plan["cycles"]),
                   "--start", str(start), "--seed", str(self.plan["seed"]), "--settle", str(self.plan["settle"]),
                   "--fault-plan", f"{root}/faults.json", "--files"]
        if login := self.plan["load"].get("initial_login"):
            command += ["--login-lead", str(login["lead_seconds"]), "--login-spacing", str(login["spacing_seconds"])]
        if self.plan["load"].get("interactions"):
            command.append("--interactions")
        if self.plan["load"].get("profile_avatar"):
            command.append("--profile-avatar")
        if self.plan["load"].get("mutations"):
            command.append("--mutations")
        if self.plan["load"].get("bundle"):
            command.append("--bundle")
        if self.plan["load"].get("bundle_gc"):
            command.append("--bundle-gc")
        if self.plan["load"].get("transfer"):
            command.append("--transfer")
        if self.plan["load"].get("restart_paused_upload"):
            command.append("--restart-paused-upload")
        if self.plan["load"].get("shared_file_search"):
            command.append("--shared-file-search")
        if self.plan["load"].get("signals"):
            command.append("--signals")
        if self.plan["load"].get("group_lifecycle"):
            command.append("--group-lifecycle")
        if self.plan["load"].get("unread_navigation"):
            command.append("--unread-navigation")
        if rejoin := self.plan["load"].get("group_rejoin"):
            command.append("--rejoin")
            if rejoin["roles"]["member"] in actors:
                command += ["--invite-file", f"{root}/rejoin-invite.secret"]
        env = [f"PYTHONPATH={kit}/pydeps", f"LD_LIBRARY_PATH={kit}/lib", f"QT_PLUGIN_PATH={kit}/plugins",
               "PYTHONDONTWRITEBYTECODE=1", "PYTHONOPTIMIZE=", "CHAT_DIAGNOSTICS=1", f"CHAT_SOAK_PASSWORD_FILE={root}/load.secret",
               f"CHAT_SOAK_WORKER_PID_FILE={root}/{suffix.lower()}.pid"]
        if platform == "wayland":
            runtime = "/run/user/1000"
            env += [f"XDG_RUNTIME_DIR={runtime}", f"DBUS_SESSION_BUS_ADDRESS=unix:path={runtime}/bus", "WAYLAND_DISPLAY=wayland-0"]
        else:
            command = ["/usr/bin/dbus-run-session", "--", *command]
        self.unit(key, suffix.lower(), command, namespace=namespace, environments=env)

    def schedule_faults(self, start):
        if not self.networks:
            raise ValueError("no qualifying weak network group")
        window = self.plan["duration_seconds"]
        if self.plan["network_profile"] == "smoke":
            schedule = [(53, "offline", 5), (167, "down-only", 30), (425, "offline", 5)]
        elif window < 3600:
            schedule = [(int(window * fraction), mode, seconds) for fraction, mode, seconds in
                        ((.17, "offline", 5), (.46, "down-only", 30), (.76, "offline", 5))]
        else:
            modes = (("offline", 5), ("down-only", 30), ("offline", 120),
                     ("down-only", 120), ("offline", 30), ("down-only", 5))
            interval = self.plan["interval"]
            slots = [n * interval - 6 for n in range(18 if interval == 60 else 2, window // interval, 4)]
            if len(slots) < len(modes):
                raise ValueError("not enough independent long-stage fault slots")
            schedule = [(slots[i * (len(slots) - 1) // (len(modes) - 1)], mode, seconds)
                        for i, (mode, seconds) in enumerate(modes)]
        scheduled = [event for event in schedule if event[0] + event[2] + RECOVERY_MARGIN < window]
        if not scheduled:
            raise ValueError("no fault and restoration fit inside the load window")
        for index, (offset, mode, duration) in enumerate(scheduled, start=1):
            key, lane, profile = self.networks[(index - 1) % len(self.networks)]
            event = dict(id=index, node=key, lane=lane, utc=start + offset, mode=mode, duration=duration)
            self.control(key, lane, "calendar", index, event["utc"], mode, duration, profile)
            self.faults.append(event)
        write(self.path / "faults.json", self.faults)

    def status_of(self, item, *, require_running=False):
        key, name, root, _ = item
        fields = ["systemctl", *([] if root else ["--user"]), "show", name + ".service",
                  "-p", "ActiveState", "-p", "SubState", "-p", "Result", "-p", "ExecMainStatus"]
        results = dict(line.split("=", 1) for line in ssh(self.nodes[key], *fields).decode().splitlines() if "=" in line)
        if require_running and (results.get("ActiveState"), results.get("SubState")) != ("active", "running"):
            raise ValueError(f"{key}:{name} stopped unexpectedly: {results}")
        return results

    def sample(self):
        actors = {}
        self.check_budget()
        resources = {}
        for key in self.plan["guests"]:
            sample = json.loads(ssh(self.nodes[key], "/usr/bin/python3", "-c", SAMPLE, f"{self.remotes[key]}/clients"))
            actors.update(sample["actors"])
            current = resources[key] = sample["resources"]
        with (self.path / "resources.jsonl").open("a") as stream:
            stream.write(json.dumps(dict(guests=resources, physical_host=self.host_resources)) + "\n")
        for key, current in resources.items():
            if current["bytes_available"] < 5 * 1024**3 or current["memory_available"] < self.nodes[key]["min_memory_bytes"]:
                raise ValueError(f"Guest {key} crossed storage or memory guard: {current}")
            self.check_swap(key, current, self.site["storage_guard"]["max_swap_written_bytes"])
        self.actors.update(actors)
        fatal = [actor for actor, events in actors.items() if "actor_error" in events]
        if fatal:
            self.update(self.state["state"], healthy_clients=len(actors) - len(fatal))
            raise ValueError(f"Qt actors failed; stopped before continuing unsupervised: {fatal}")
        for item in self.active:
            self.status_of(item, require_running=True)
        return actors

    def load(self):
        _, start = self.clocks
        duration = self.plan["duration_seconds"]
        end = start + duration
        ready = False
        while True:
            self.abort_if_requested()
            now = time.monotonic()
            if now >= end:
                return
            current = self.sample()
            ready = sum("ready" in status for status in current.values()) == self.plan["actual_clients"] or ready
            if now >= start + 15 and not ready:
                raise ValueError(f"only {len(current)} actors have started")
            elapsed = min(duration, max(0, int(now - start)))
            bundle = self.plan["load"].get("bundle")
            if self.plan["load"].get("bundle_gc") and elapsed >= bundle["cycle"] * self.plan["interval"] and not self.silo_object_collected:
                self.sample_bundle_object()
            if ready and now >= start and (point := elapsed // 900) > self.last_audit:
                result = self.audit_database()
                write(self.path / f"live-db-{point:02}.json", result)
                self.last_audit = point
                if result["references_without_file"]:
                    raise ValueError("live database has attachment references without metadata")
            if ready and (point := elapsed // 1800) > self.last_intents:
                self.audit_intents(point)
                self.last_intents = point
            self.update("RUNNING" if now >= start else "PREPARING", healthy_clients=len(current),
                        continuous_seconds=elapsed, elapsed_seconds=elapsed,
                        planned_offline=sum(fault["utc"] <= time.time() < fault["utc"] + fault["duration"] for fault in self.faults))
            delay = min(5 if now < start + 15 else 45, end - time.monotonic())
            self.wait_control(max(0, delay))

    def wait_control(self, delay):
        until = time.monotonic() + delay
        while time.monotonic() < until:
            self.abort_if_requested()
            time.sleep(max(0, min(1, until - time.monotonic())))

    def finish_workers(self, normal):
        for key, lane, _ in self.networks:
            try:
                self.control(key, lane, "recover")
            except (OSError, subprocess.SubprocessError) as error:
                self.status_errors.append(str(error))
        workers = [item for item in self.active if item[3] != "backend"]
        if not normal:
            for key, name, _, suffix in workers:
                try:
                    ssh(self.nodes[key], "/usr/bin/python3", "-c", STOP_WORKER, f"{self.remotes[key]}/{suffix}.pid", name)
                except (OSError, subprocess.SubprocessError) as error:
                    self.status_errors.append(f"worker {key}:{name} not signalled: {error}")
        deadline = time.monotonic() + self.plan["settle"] + (55 if normal else 140)
        while workers and time.monotonic() < deadline:
            self.abort_if_requested() if normal else None
            for item in workers.copy():
                state = self.status_of(item)
                if state.get("SubState") == "exited" or state.get("ActiveState") in ("inactive", "failed"):
                    if state.get("Result") != "success" or state.get("ExecMainStatus") != "0":
                        self.status_errors.append(f"{item[0]}:{item[1]} {state}")
                    workers.remove(item)
            if workers:
                time.sleep(5)
        if workers:
            self.status_errors.append(f"actors failed to exit by convergence deadline: {workers}")

    def stop_units(self):
        for key, name, root, _ in reversed(self.active):
            try:
                if self.status_of((key, name, root, _)).get("ActiveState") == "inactive":
                    continue
                (root_ssh if root else ssh)(self.nodes[key], "systemctl", *([] if root else ["--user"]), "stop", name + ".service")
            except (OSError, subprocess.SubprocessError) as error:
                self.status_errors.append(f"stop {key}:{name}: {error}")

    def archive(self, key, source, destination, patterns, *, required):
        host = self.nodes[key]
        with tempfile.TemporaryDirectory(dir=destination.parent, prefix=".collect-") as folder:
            staged = Path(folder) / "files"
            staged.mkdir()
            with tempfile.TemporaryFile() as bundle:
                command = shlex.join(["/usr/bin/python3", "-c", COLLECT, source, SOURCE_CHECKSUMS, *patterns])
                local([host["ssh"], command], stdout=bundle, timeout=180)
                bundle.seek(0)
                with tarfile.open(fileobj=bundle) as tar:
                    tar.extractall(staged, filter="data")
            expected = read(staged / SOURCE_CHECKSUMS)
            received = archive_files(staged)
            if missing := sorted(set(required) - received):
                raise ValueError(f"missing collected evidence in {source}: {missing}")
            if set(expected) != received or any(digest(staged / name) != sha for name, sha in expected.items()):
                raise ValueError(f"archive file list or digest mismatch: {source}")
            self.redact_logs(staged)
            staged.rename(destination)

    def redact_logs(self, folder):
        for file in list(folder.rglob("*.log*")):
            if not file.is_file():
                continue
            redacted = file.with_suffix(file.suffix + ".checked")
            protected = False
            with file.open("rb") as source, redacted.open("wb") as output:
                for line in source:
                    if PROTECTED.search(line):
                        protected = True
                    else:
                        output.write(line)
            redacted.replace(file)
            if protected:
                self.status_errors.append(f"protected trace line removed from {file.name}")

    def sample_bundle_object(self):
        kit = self.backend["kit"]
        candidate = self.backend["candidate"]
        command = ["/usr/bin/env", "-u", "OPENAI_API_KEY", f"LD_LIBRARY_PATH={kit}/lib", f"PYTHONPATH={candidate}/frozen/silo-audit-deps",
                   "/usr/bin/python3", "-B", f"{candidate}/frozen/soak_silo_audit.py", f"{self.remotes[self.backend_key]}/backend",
                   f"{kit}/silo", f"127.0.0.1:{self.site['endpoint']['silo_port']}", f"bundle-{self.plan['seed']}.bin"]
        if self.silo_object_key:
            command += ["--key", self.silo_object_key]
        observation = json.loads(ssh(self.backend, *command, timeout=20))
        with (self.path / "silo-object-audit.jsonl").open("a") as stream:
            stream.write(json.dumps(observation) + "\n")
        if observation.get("key"):
            self.silo_object_key = observation["key"]
        self.silo_object_collected = (observation.get("head_status") == 404 and observation.get("file") is None and
                                      observation.get("counts") == {"direct": 0, "bundle": 0, "cleanup": 0})

    def audit_database(self, *, final=False):
        kit = self.backend["kit"]
        candidate = self.backend["candidate"]
        options = ["--final"] if final else []
        return json.loads(ssh(self.backend, "/usr/bin/env", f"LD_LIBRARY_PATH={kit}/lib", "/usr/bin/python3",
                              f"{candidate}/frozen/soak_db_audit.py", f"{self.remotes[self.backend_key]}/backend/chat.sqlite",
                              *options, timeout=25))

    def audit_intents(self, point):
        issues, actors = [], set()
        for guest, node in self.nodes.items():
            actors_at_node = {actor: self.live_offsets[actor] for lane, members in self.plan["placement"].items()
                              if lane[:-1] == guest for actor in members}
            if not actors_at_node:
                continue
            offsets, events = json.loads(ssh(node, "/usr/bin/python3", "-c", LIVE_EVENTS, f"{self.remotes[guest]}/clients",
                                            regular_input=json.dumps(actors_at_node).encode(), timeout=30))
            self.live_offsets.update({int(actor): offset for actor, offset in offsets.items()})
            for event in events:
                kind = event["event"]
                if kind == "model_health":
                    actors.add(event["actor"])
                elif kind == "intent":
                    operation = event["operation"]
                    if operation in self.live_pending:
                        issues.append([operation, "duplicate_independent_intent"])
                    self.live_pending[operation] = [event, None, None]
                elif kind in ("actor_error", "attachment_deadline", "attachment_identity_changed"):
                    issues.append([event["actor"], kind, event.get("operation"), event.get("phase")])
                elif (operation := event["operation"]) in self.live_pending:
                    item = self.live_pending[operation]
                    item[1 if kind == "settled" else 2] = event["row" if kind == "settled" else "sha256"]
        cutoff = time.time() - 600
        mature = [item for item in self.live_pending.values() if item[0]["utc"] <= cutoff]
        for item in mature:
            del self.live_pending[item[0]["operation"]]
        kit = self.backend["kit"]
        frozen = f"{self.backend['candidate']}/frozen"
        result = json.loads(ssh(self.backend, "/usr/bin/env", f"LD_LIBRARY_PATH={kit}/lib",
                                f"PYTHONPATH={kit}/pydeps", "/usr/bin/python3", "-B", f"{frozen}/soak_workers.py",
                                "live-intents", f"{self.remotes[self.backend_key]}/backend/chat.sqlite",
                                regular_input=json.dumps(mature).encode(), timeout=45))
        result["issues"].extend(issues)
        result["healthy_evidence_missing"] = sorted(self.live_offsets.keys() - actors)
        result["in_flight"] = len(self.live_pending)
        write(self.path / f"live-reconcile-{point:02}.json", result)
        self.live_issues.extend(result["issues"])

    def collect(self):
        for key, _, _, _ in self.active:
            path = self.path / f"node-{key}"
            if not path.exists():
                required = [f"clients/actor{actor:03}/{name}"
                            for lane, actors in self.plan["placement"].items() if lane[:-1] == key
                            for actor in actors for name in ("client.log", "events.jsonl", "fixtures.jsonl")]
                try:
                    self.archive(key, self.remotes[key], path, ["*.log", "clients/*/*.jsonl", "clients/*/client.log"],
                                 required=required)
                except (OSError, ValueError, subprocess.SubprocessError, tarfile.TarError) as error:
                    self.status_errors.append(f"Guest {key} evidence: {error}")
        for key, lane, _ in self.networks:
            try:
                self.control(key, lane, "cleanup")
                root_ssh(self.nodes[key], "systemctl", "stop", f"cs-{self.id}-{lane}-cleanup.timer")
            except (OSError, subprocess.SubprocessError) as error:
                self.status_errors.append(f"network cleanup {key}:{lane}: {error}")
            try:
                log = root_ssh(self.nodes[key], "cat", f"/run/chat-soak-{self.id}/network-{lane}.log")
                (self.path / f"network-{key}-{lane}.log").write_bytes(log)
            except (OSError, subprocess.SubprocessError) as error:
                self.status_errors.append(f"network evidence {key}:{lane}: {error}")
        if not self.active:
            return
        backend = self.remotes[self.backend_key]
        self.archive(self.backend_key, f"{backend}/backend", self.path / "backend-logs", ["server.log*", "silo.log*"],
                     required=("server.log", "silo.log"))
        write(self.path / "final-db.json", self.audit_database(final=True))
        kit = self.backend["kit"]
        admin = f"{self.backend['candidate']}/frozen/chat_admin.py"
        backup = f"{backend}/snapshot"
        for subcommand, args in (("backup", [backup]), ("verify-backup", [backup])):
            result = ssh(self.backend, "/usr/bin/env", f"LD_LIBRARY_PATH={kit}/lib", "/usr/bin/python3", admin,
                         "--db", f"{backend}/backend/chat.sqlite", subcommand, *args, timeout=120)
            (self.path / f"{subcommand}.log").write_bytes(result)
        self.archive(self.backend_key, backup, self.path / "snapshot",
                     ["*.sqlite3", "*.sha256", "chat.sqlite3.archives/*.sqlite3"],
                     required=("chat.sqlite3", "database.sha256"))

    def check_network(self):
        logs = {(node, lane): (self.path / f"network-{node}-{lane}.log").read_text().splitlines()
                for node, lane, _ in self.networks}
        traffic = {}
        for (node, lane), lines in logs.items():
            records = [line for line in lines if "event=traffic " in line]
            if len(records) != 1:
                raise ValueError(f"missing or duplicate traffic counters: {node}:{lane}")
            counters = dict(field.split("=") for field in records[0].split()[4:])
            if counters.keys() != {"chat_up", "chat_down", "silo_up", "silo_down"}:
                raise ValueError(f"incomplete traffic counters: {node}:{lane}")
            packets = {key: int(value) for key, value in counters.items()}
            required = packets if self.plan["actual_clients"] >= 30 else ("chat_up", "chat_down")
            if any(packets[key] <= 0 for key in required):
                raise ValueError(f"no qualifying lane traffic: {node}:{lane} {packets}")
            traffic[f"{node}:{lane}"] = packets
        observed = []
        for event in self.faults:
            times = {}
            for line in logs[event["node"], event["lane"]]:
                if f"id={event['id']} " not in line or "event=" not in line:
                    continue
                utc, mono, phase, _lane, *fields = line.split()
                phase = phase.split("=")[1]
                if phase not in ("applied", "restored"):
                    continue
                if phase in times:
                    raise ValueError(f"duplicate network observation: {event}, {phase}")
                properties = dict(field.split("=", 1) for field in fields)
                expected = ("mode", event["mode"]) if phase == "applied" else (
                    "profile", next(profile for node, lane, profile in self.networks
                                    if (node, lane) == (event["node"], event["lane"])))
                if properties.get(expected[0]) != expected[1]:
                    raise ValueError(f"unexpected network shaping: {event}, {phase}, {properties}")
                times[phase] = (datetime.fromisoformat(utc[:26] + "+00:00").timestamp(), float(mono.split("=")[1]))
            if not {"applied", "restored"} <= times.keys():
                raise ValueError(f"missing fault observation {event}")
            delta = times["applied"][0] - event["utc"]
            duration = times["restored"][1] - times["applied"][1]
            restored_delay = times["restored"][0] - times["applied"][0] - duration
            if abs(delta) > 1 or abs(duration - event["duration"]) > 1.5 or abs(restored_delay) > 1.5:
                raise ValueError(f"fault timing exceeded frozen tolerance: {event}, {delta}, {duration}")
            observed.append(dict(**event, actual_delay=delta, actual_duration=duration))
        write(self.path / "network-traffic.json", traffic)
        return observed

    def reconcile(self):
        if self.status_errors:
            raise ValueError(f"unresolved runtime or evidence problems: {self.status_errors}")
        network = self.check_network()
        write(self.path / "network-observed.json", network)
        database = read(self.path / "final-db.json")
        active_sessions = sum(row["sessions"] for row in database["sessions"])
        installations = sum(row["installations"] for row in database["sessions"])
        if (database["references_without_file"] or database["unreferenced_files"] or database["counts"]["attachment_uploads"]
                or (active_sessions, installations) != (self.plan["actual_clients"],) * 2):
            raise ValueError("final database has unresolved files/tasks or unexpectedly changed login sessions")
        result = self.path / "reconcile.json"
        env = dict(command_env(), PYTHONPATH=self.site["local_pydeps"], PYTHONDONTWRITEBYTECODE="1")
        env.pop("PYTHONOPTIMIZE", None)
        command = [sys.executable, str(self.candidate / "frozen/soak_workers.py"), "reconcile", str(self.path),
                   str(self.path / "roster.json"), str(self.path / "snapshot/chat.sqlite3"), "--cycles", str(self.plan["cycles"])]
        if self.plan["load"].get("profile_avatar"):
            command += ["--profile-seed", str(self.plan["seed"])]
        if self.plan["load"].get("mutations"):
            command += ["--mutation-seed", str(self.plan["seed"])]
        if self.plan["load"].get("bundle"):
            command += ["--bundle-seed", str(self.plan["seed"])]
        if self.plan["load"].get("bundle_gc"):
            command += ["--bundle-gc-audit", str(self.path / "silo-object-audit.jsonl")]
        if self.plan["load"].get("transfer"):
            command += ["--transfer-seed", str(self.plan["seed"])]
        if self.plan["load"].get("restart_paused_upload"):
            command.append("--restart-paused-upload")
        if self.plan["load"].get("shared_file_search"):
            command.append("--shared-file-search")
        if self.plan["load"].get("signals"):
            command.append("--signals")
        if self.plan["load"].get("group_lifecycle"):
            command += ["--group-seed", str(self.plan["seed"])]
        if self.plan["load"].get("unread_navigation"):
            command += ["--unread-seed", str(self.plan["seed"])]
        if self.plan["load"].get("group_rejoin"):
            command += ["--rejoin-seed", str(self.plan["seed"])]
        with result.open("w") as output:
            subprocess.run(command, env=env, stdout=output, check=True, timeout=300)
        if self.live_issues:
            raise ValueError(f"confirmed during incremental reconciliation: {self.live_issues[:20]}")
        load_starts = {}
        terms = {}
        searches = {}
        actor_stats = {}
        for file in self.path.glob("node-*/clients/actor*/events.jsonl"):
            with file.open() as source:
                for line in source:
                    event = json.loads(line)
                    actor = event["actor"]
                    if event["event"] == "ready":
                        load_starts[actor] = event["load_start_monotonic"]
                        actor_stats[actor] = {"host": event["host"], "platform": event["platform"], "writes": 0, "reads": 0}
                    elif event["event"] == "intent":
                        cycle = int(event["operation"].rsplit("-", 1)[1])
                        delay = event["monotonic"] - load_starts[actor] - cycle * self.plan["interval"]
                        if not 0 <= delay <= self.plan["interval"] / 2:
                            raise ValueError(f"actor cadence drifted: {actor}, cycle {cycle}, delay {delay}")
                        actor_stats[actor]["writes"] += 1
                    elif event["event"] == "model":
                        actor_stats[actor]["reads"] += 1
                    elif event["event"] in ("search_intent", "search_match", "search_unconfirmed"):
                        searches.setdefault(event["operation"], []).append(event["event"])
                    elif event["event"] == "end_of_load" and not event["interrupted"]:
                        terms[actor] = event["monotonic"]
        expected = set(range(self.plan["actual_clients"]))
        if set(terms) != expected or set(load_starts) != expected:
            raise ValueError("missing actor continuous-load proof")
        elapsed = min(terms[actor] - load_starts[actor] for actor in expected)
        if elapsed < self.plan["duration_seconds"]:
            raise ValueError(f"continuous workload ended early: {elapsed}")
        if missing := [operation for operation, events in searches.items() if events != ["search_intent", "search_match"]]:
            raise ValueError(f"search observations did not converge: {missing}")
        roster = read(self.path / "roster.json")
        if len(roster) != len(expected) or {client["actor"] for client in roster} != expected or set(actor_stats) != expected:
            raise ValueError("client roster and observed instances differ")
        native, offscreen = 0, 0
        for lane, assigned in self.plan["placement"].items():
            for index, actor in enumerate(assigned):
                platform = "wayland" if lane.endswith("A") and index == 0 else "offscreen"
                if actor_stats[actor]["platform"] != platform or actor_stats[actor]["host"] != f"{lane[:-1]}-{lane[-1]}":
                    raise ValueError(f"actor {actor} differs from frozen platform or lane")
                native += platform == "wayland"
                offscreen += platform == "offscreen"
        write(self.path / "client-instances.json", [
            dict(person, **actor_stats[person["actor"]]) for person in roster])
        files = evidence_files(self.path, self.plan)
        manifest = self.path / STAGE_CHECKSUMS
        write(manifest, {name: digest(self.path / name) for name in files})
        return dict(continuous_seconds=self.plan["duration_seconds"], actual_min_actor_seconds=elapsed,
                    reconciliation=read(result), network=network, hosts=self.plan["physical_hosts"],
                    guests=self.plan["guests"], host_scope=self.plan["host_scope"],
                    platforms=dict(wayland_probe=native, offscreen_probe=offscreen, formal_release=0, standalone_sdk=0),
                    network_traffic=read(self.path / "network-traffic.json"),
                    actors={str(actor): stats for actor, stats in actor_stats.items()}, searches=len(searches),
                    verified_runtime_sha256=self.config["runtime_sha256"], evidence_complete=True,
                    evidence_manifest_sha256=digest(manifest))

    def execute(self):
        result = "BLOCKED"
        reason = None
        details = {}
        try:
            self.setup()
            result = "FAILED"
            self.load()
            self.update("DRAINING", continuous_seconds=self.plan["duration_seconds"])
            self.finish_workers(normal=True)
        except Interrupted as error:
            result, reason = "ABORTED", str(error)
        except Exception as error:
            reason = f"{type(error).__name__}: {error}"
        if reason and len(self.active) > 1:
            self.update("DRAINING", cause=reason, terminal_intent=result)
            try:
                self.finish_workers(normal=False)
            except Exception as error:
                self.status_errors.append(f"failed to collect late worker state: {type(error).__name__}: {error}")
        try:
            self.stop_units()
            self.update("RECONCILING", cause=reason)
            self.collect()
            if reason is None:
                details = self.reconcile()
                result = "PASSED"
        except Exception as error:
            reason = reason or f"{type(error).__name__}: {error}"
            self.status_errors.append(str(error))
        final = self.state | details | dict(state=result, reason=reason, updated_utc=time.time(),
                                           issues=self.status_errors, candidate_sha256=self.spec["candidate_sha256"],
                                           stage_sha256=digest(self.path / "manifest.json"))
        final["final_limitations"] = final_issues(self.path, self.spec, self.config, final)
        final["final_pass"] = not final["final_limitations"]
        write(self.path / "report.json", final)
        write(self.path / "status.json", final)
        return 0 if result == "PASSED" else 1


def requested_signal(signum, _frame):
    raise Interrupted(f"supervisor received {signal.Signals(signum).name}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(2)
    signal.signal(signal.SIGTERM, requested_signal)
    raise SystemExit(Stage(Path(sys.argv[1])).execute())
