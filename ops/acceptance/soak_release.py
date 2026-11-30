"""Bind separately qualified Release artifacts to their scoped source patches."""

from pathlib import Path
import subprocess

from soak import command_env, digest

UI_REGRESSIONS = frozenset({"desktop", "reading_navigation", "conversation_folders", "folder_interaction",
                            "login_sessions", "soak_rejoin_check"})


SERVER_REPAIR_FILES = frozenset({"README.md", "src/attachment_request.cpp", "src/main.cpp", "src/s3_objects.cpp", "src/s3_objects.hpp",
                                "src/s3_signer.cpp", "src/s3_signer.hpp", "src/send_message_request.cpp"})
SERVER_REGRESSIONS = frozenset({"s3_worker_pressure_check", "s3_connect_retry_check", "s3_transport", "soak_interactions_check"})


def source_identity(repo, paths):
    def git(*args):
        return subprocess.run(["git", "-C", repo, *args], env=command_env(), check=True,
                              capture_output=True, timeout=15).stdout

    return git("rev-parse", "HEAD").decode().strip(), git("diff", "--binary", "HEAD", "--", *paths)


def server_artifact(source, repo, base, output, dirty):
    """Return the qualified server and leave any client changes for independent validation."""
    if not source:
        return base / "release/server", None, dirty
    entries = dirty.splitlines()
    wanted = {f" M {name}" for name in SERVER_REPAIR_FILES}
    if not wanted.issubset(entries):
        raise ValueError("qualified server rebuild is scoped to the tracked attachment repair")
    root = Path(source).resolve(strict=True)
    head, patch = source_identity(repo, sorted(SERVER_REPAIR_FILES))
    if head != (root / "server-base.txt").read_text().strip() or not patch or patch != (root / "server.patch").read_bytes():
        raise ValueError("qualified server rebuild does not match the base and exact attachment patch")
    server = root / "release-server/server"
    server_sha, probe_sha = digest(server), digest(root / "qt_probe")
    if (server_sha != (root / "server.sha256").read_text().split()[0]
            or probe_sha != (root / "probe.sha256").read_text().split()[0]):
        raise ValueError("qualified server or interaction probe differs from the tested build")
    statuses = [tuple(row.split()) for row in (root / "release-exit-status").read_text().splitlines()]
    if sorted(statuses) != sorted((name, "0") for name in SERVER_REGRESSIONS):
        raise ValueError("required Release attachment and interaction checks did not all pass exactly once")
    files = ("server-base.txt", "server.patch", "configure-release.log", "build-release.log", "server.sha256",
             "probe.sha256", "release-exit-status", *(f"release-check-{name}.log" for name in sorted(SERVER_REGRESSIONS)))
    (output / "server.patch").write_bytes(patch)
    return server, {"evidence": str(root), "server_sha256": server_sha, "probe_sha256": probe_sha,
                    "qualification_sha256": {name: digest(root / name) for name in files}}, "\n".join(
                        row for row in entries if row not in wanted)


def artifacts(source, repo, base, output, dirty):
    """Accept the tested client only for the identical product patch and base."""
    if not source:
        if dirty:
            raise ValueError("production source differs from the qualified build")
        return base / "release", None

    root = Path(source).resolve(strict=True)
    if dirty.splitlines() != [" M qt/src/main_window.cpp"]:
        raise ValueError("qualified UI rebuild is scoped to the tracked window-sizing fix")
    head, product_patch = source_identity(repo, ["qt/src/main_window.cpp"])
    if head != (root / "product-base.txt").read_text().strip() or not product_patch or product_patch != (root / "product.patch").read_bytes():
        raise ValueError("qualified UI rebuild does not match the base and exact window patch")
    release = root / "release"
    client = release / "qt/client"
    binary_sha = digest(client)
    if (root / "client.sha256").read_text().split()[0] != binary_sha:
        raise ValueError("rebuilt client differs from its recorded build digest")
    for shot in ("fit-03/local-artifact.log", "fit-03/guest-artifact.log", "fit-03/verify-send.log"):
        if not (root / shot).is_file():
            raise ValueError(f"missing native retest proof: {shot}")
    if any((root / f"fit-03/{place}-artifact.log").read_text().split()[0] != binary_sha for place in ("local", "guest")):
        raise ValueError("native retest used a different client")
    if (root / "fit-03/verify-send.log").read_text().strip() != "PASS one exact UI-submitted message":
        raise ValueError("native UI message check did not pass")
    results = [tuple(row.split()) for row in (root / "rebuilt-exit-status").read_text().splitlines()]
    if sorted(results) != sorted((name, "0") for name in UI_REGRESSIONS):
        raise ValueError("rebuilt Qt regressions did not all pass exactly once")
    probe_sha = digest(root / "qt_probe")
    if probe_sha != (root / "probe.sha256").read_text().split()[0]:
        raise ValueError("regression probe digest differs")
    (output / "product.patch").write_bytes(product_patch)
    files = ("product-base.txt", "product.patch", "configure.log", "build-fit-02.log", "client.sha256", "probe.sha256",
             "rebuilt-exit-status", "fit-03/local-artifact.log", "fit-03/guest-artifact.log", "fit-03/verify-send.log",
             *(f"rebuilt-{test}.log" for test in sorted(UI_REGRESSIONS)))
    return release, {"evidence": str(root), "client_sha256": binary_sha, "probe_sha256": probe_sha, "qualification_sha256": {
        file: digest(root / file) for file in files}}
