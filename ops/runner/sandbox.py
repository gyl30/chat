from collections.abc import Callable
import os
from pathlib import Path
import selectors
import subprocess
import time


class BuildError(Exception):
    pass


_SYSTEM = (
    "/usr/bin", "/usr/include", "/usr/lib", "/usr/lib64", "/usr/share",
    "/etc/alternatives", "/etc/ld.so.cache", "/etc/fonts",
)


def _toolchain(path: Path) -> Path:
    resolved = path.resolve(strict=True)
    for location in (path, resolved):
        parts = location.parts
        if (location.anchor != "/" or ".." in parts or len(parts) < 3 or location == Path.home()
                or parts[1] in {"build", "src", "proc", "dev", "sys", "run", "etc"}
                or {".ssh", ".aws", ".gnupg", ".codex", ".claude", ".X11-unix"}.intersection(parts)):
            raise BuildError("工具链挂载路径无效")
    if not (resolved.is_file() or resolved.is_dir()):
        raise BuildError("工具链只能挂载普通文件或目录")
    return resolved


def _sandbox(source: Path, output: Path, mounts: list[str], env: dict[str, str]) -> list[str]:
    source, output = source.resolve(strict=True), output.resolve(strict=True)
    if not source.is_dir() or (source / ".git").exists() or source.is_relative_to(output):
        raise BuildError("需要独立的源码快照")
    if output.is_relative_to(source) or any(output.iterdir()):
        raise BuildError("构建目录必须独立且为空")
    args = [
        "/usr/bin/bwrap", "--unshare-user", "--unshare-all", "--die-with-parent",
        "--cap-drop", "ALL", "--hostname", "runner", "--proc", "/proc", "--dev", "/dev",
        "--dev-bind", "/dev/null", "/dev/tty",
        "--tmpfs", "/tmp", "--dir", "/tmp/home", "--dir", "/tmp/.X11-unix",
        "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib",
        "--symlink", "usr/lib64", "/lib64",
        "--ro-bind", str(source), "/src", "--bind", str(output), "/build",
    ]
    for path in _SYSTEM:
        args.extend(["--ro-bind-try", path, path])
    for path in mounts:
        args.extend(["--ro-bind", str(_toolchain(Path(path))), path])
    environment = {"LANG": "C.UTF-8", "PATH": "/usr/bin:/bin", **env, "HOME": "/tmp/home"}
    for name, value in environment.items():
        args.extend(["--setenv", name, value])
    return args + [
        "--remount-ro", "/", "--chdir", "/build", "--",
        "/usr/bin/prlimit", "--as=3221225472", "--fsize=268435456",
        "--nproc=128", "--nofile=1024", "--core=0", "--",
    ]


def _execute(args: list[str], deadline: float) -> None:
    with subprocess.Popen(
        args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        cwd="/", env={},
    ) as process, selectors.DefaultSelector() as events:
        try:
            events.register(process.stdout, selectors.EVENT_READ)
            tail = bytearray()
            total = 0
            while True:
                left = deadline - time.monotonic()
                if left <= 0 or not events.select(left):
                    raise BuildError("构建或验收超时")
                chunk = os.read(process.stdout.fileno(), 65536)
                if not chunk:
                    break
                total += len(chunk)
                if total > 4 * 1024 * 1024:
                    raise BuildError("单步输出超过 4 MiB")
                tail.extend(chunk)
                del tail[:-8192]
            code = process.wait(timeout=deadline - time.monotonic())
            if code:
                detail = tail.decode("utf-8", "replace").replace("\x00", "").strip()
                raise BuildError(f"退出码 {code}\n{detail}")
        except subprocess.TimeoutExpired:
            raise BuildError("构建或验收超时") from None
        finally:
            if process.poll() is None:
                process.kill()


def verify(
    source: Path, output: Path, commands: list[list[str]], *, mounts: list[str],
    env: dict[str, str], timeout: int, progress: Callable[[str], None],
) -> None:
    if not commands or any(not isinstance(cmd, list) or not cmd or not cmd[0] for cmd in commands):
        raise BuildError("请配置构建和验收命令")
    if type(timeout) is not int or not 1 <= timeout <= 86400:
        raise BuildError("构建超时应为 1 到 86400 秒")
    deadline = time.monotonic() + timeout
    try:
        sandbox = _sandbox(source, output, mounts, env)
        for index, cmd in enumerate(commands, 1):
            step = f"验收 {index}/{len(commands)} · {Path(cmd[0]).name}"
            progress(step)
            try:
                _execute(sandbox + cmd, deadline)
            except BuildError as error:
                raise BuildError(f"{step}\n{error}") from error
    except (OSError, ValueError) as error:
        raise BuildError(f"无法启动隔离构建，请检查 bubblewrap、prlimit 和工具链挂载（{error}）") from error
