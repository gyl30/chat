import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest
from unittest.mock import patch

if __package__:
    from .sandbox import BuildError, verify
else:
    from sandbox import BuildError, verify


class SandboxTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.src = root / "input"
        self.out = root / "out"
        self.src.mkdir()
        self.out.mkdir()
        self.secret = root / "private"
        self.secret.write_text("unrelated")
        self.history = []

    def check(self, *scripts, timeout=8, env=None, mounts=None):
        verify(
            self.src, self.out, [["python3", "-c", script] for script in scripts],
            env=env or {}, mounts=mounts or [], timeout=timeout, progress=self.history.append,
        )

    def test_private_build_with_loopback(self):
        (self.src / "hello").write_text("world")
        tool = self.src.parent / "toolchain"
        tool.write_text("example")
        with patch.dict(os.environ, CHAT_BOT_TOKEN="private", DISPLAY=":0"):
            self.check(
                f"""
import os, resource, socket
from pathlib import Path

assert not Path({str(self.secret)!r}).exists()
assert not Path("/etc/passwd").exists()
assert os.stat("/dev/null").st_rdev == os.stat("/dev/tty").st_rdev
assert not os.access("/src/hello", os.W_OK)
assert not os.access({str(tool)!r}, os.W_OK)
assert os.getcwd() == "/build"
assert os.environ["HOME"] == "/tmp/home"
assert "DISPLAY" not in os.environ and "CHAT_BOT_TOKEN" not in os.environ
assert os.environ["LABEL"] == "example" == Path({str(tool)!r}).read_text()
assert all(resource.getrlimit(limit)[1] > 0 for limit in (
    resource.RLIMIT_AS, resource.RLIMIT_NPROC, resource.RLIMIT_FSIZE, resource.RLIMIT_NOFILE))
assert [p.split(":")[0].strip() for p in Path("/proc/net/dev").read_text().splitlines()[2:]] == ["lo"]
with socket.socket() as listener:
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    with socket.create_connection(listener.getsockname(), timeout=1):
        listener.accept()[0].close()
Path("/tmp/local").touch()
Path("result").write_bytes(Path("/src/hello").read_bytes())
""",
                "from pathlib import Path; assert not Path('/tmp/local').exists(); assert Path('result').read_text() == 'world'",
                env={"LABEL": "example"}, mounts=[str(tool)],
            )
        self.assertEqual((self.out / "result").read_text(), "world")
        self.assertEqual(len(self.history), 2)

    def test_failure_keeps_diagnostic_tail_and_skips_next_command(self):
        with self.assertRaisesRegex(BuildError, "编译失败") as error:
            self.check("print('x'*25000); raise SystemExit('编译失败')", "open('ran', 'w')")
        self.assertLess(len(str(error.exception)), 9000)
        self.assertFalse((self.out / "ran").exists())

    def test_log_flood(self):
        with self.assertRaisesRegex(BuildError, "输出"):
            self.check("print('x' * 5_000_000)")

    def test_timeout_closes_descendants(self):
        with self.assertRaisesRegex(BuildError, "超时"):
            self.check("""
import subprocess, sys, time
subprocess.Popen([sys.executable, "-c", "import time; time.sleep(1.4); open('late', 'w')"])
open("started", "w")
time.sleep(20)
""", timeout=1)
        self.assertTrue((self.out / "started").exists())
        time.sleep(.7)
        self.assertFalse((self.out / "late").exists())

    def test_no_unsandboxed_fallback(self):
        with patch.object(subprocess, "Popen", side_effect=FileNotFoundError) as spawn:
            with self.assertRaises(BuildError):
                self.check("open('ran', 'w')")
        self.assertEqual(spawn.call_count, 1)
        self.assertFalse((self.out / "ran").exists())

    def test_reject_empty_gate_or_reused_output(self):
        with self.assertRaises(BuildError):
            self.check()
        with self.assertRaises(BuildError):
            self.check("open('ran', 'w')", timeout=0)
        (self.out / "stale").touch()
        with self.assertRaises(BuildError):
            self.check("open('ran', 'w')")
        self.assertFalse((self.out / "ran").exists())

    def test_refuse_host_home_alias_and_repository_metadata(self):
        alias = self.src.parent / "toolchain"
        alias.symlink_to(Path.home())
        with self.assertRaises(BuildError):
            self.check("open('ran', 'w')", mounts=[str(alias)])
        (self.src / ".git").touch()
        with self.assertRaises(BuildError):
            self.check("open('ran', 'w')")
        self.assertFalse((self.out / "ran").exists())


if __name__ == "__main__":
    unittest.main()
