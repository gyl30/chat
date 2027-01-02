import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import zipfile

from sample import sample


RUNNER = Path(__file__).with_name("run.py").absolute()


class Workflow(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.config = sample(self.home)
        self.repo = Path(self.config["repo"])
        self.base = self.git("rev-parse", "HEAD")

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.repo, text=True).strip()

    def call(self, task=10, source=10, **env):
        config = self.home / "config.json"
        config.write_text(json.dumps(self.config))
        out = self.home / f"out-{task}"
        out.mkdir(exist_ok=True)
        result = subprocess.run(
            [sys.executable, str(RUNNER), str(config)], input="develop", text=True,
            capture_output=True, timeout=25, check=False,
            env=dict(os.environ, CHAT_OUTPUT_DIR=str(out), CHAT_CONTEXT="7/2/test",
                     CHAT_UPDATE_ID=str(task), CHAT_MESSAGE_ID=str(source), **env),
        )
        self.assertTrue(result.stdout, result.stderr)
        return json.loads(result.stdout.splitlines()[-1])

    def test_develop_retry_merge(self):
        answer = self.call()
        self.assertTrue(answer.get("waiting"), answer)
        self.assertEqual(self.base, self.git("rev-parse", "HEAD"))
        self.assertEqual(self.git("status","--porcelain"), "")
        with zipfile.ZipFile(self.home / "out-10/delivery.zip") as archive:
            self.assertEqual(archive.read("build/answer"), b"passed")
            self.assertEqual(archive.read("source/a.py"), b"ok")
            self.assertIn(b"b.py", archive.read("changes.patch"))
            report = json.loads(archive.read("report.json"))
        calls = (self.home / "calls").read_text().splitlines()
        self.assertEqual(calls.count("develop"), 2)
        self.assertEqual(calls.count("repair"), 1)
        self.assertEqual(calls[-1], "review")
        self.assertTrue(self.call(11)["waiting"])
        self.assertEqual((self.home / "calls").read_text().splitlines(), calls)
        self.assertEqual((self.home / "out-10/delivery.zip").read_bytes(),
                         (self.home / "out-11/delivery.zip").read_bytes())
        for task in (12,13):
            self.assertNotIn("error", self.call(task, task, CHAT_MERGE_ID="11"))
            self.assertEqual(self.git("rev-parse", "HEAD"), report["commit"])
        self.assertEqual((self.repo / "b.py").read_text(), "second")

    def test_conflicting_checkout(self):
        self.assertTrue(self.call().get("waiting"))
        (self.repo / "a.py").write_text("mine")
        self.assertIn("error", self.call(12, 12, CHAT_MERGE_ID="10"))
        self.assertEqual((self.repo / "a.py").read_text(), "mine")
        self.git("commit", "-am", "new base")
        self.assertIn("error", self.call(13, 13, CHAT_MERGE_ID="10"))

    def test_failed_checks_never_publish(self):
        self.config["repairs"] = 0
        self.assertIn("error", self.call())
        self.assertFalse(list((self.home / "out-10").iterdir()))
        self.assertIn("error", self.call(12, 12, CHAT_MERGE_ID="10"))
        self.assertEqual(self.base, self.git("rev-parse", "HEAD"))

    def program(self, code):
        return [sys.executable, "-c", "import json,sys; request=json.load(sys.stdin);" + code]

    def test_agents_must_own_disjoint_files(self):
        self.config["planner"] = self.program(
            "print(json.dumps({'tasks':[{'agent':a,'task':a,'files':['a.py']} for a in 'ab']}))"
        )
        self.assertIn("error", self.call())
        self.assertEqual(self.git("rev-parse", "HEAD"), self.base)
        self.assertFalse((self.home / "calls").exists())

    def test_reject_unassigned_edits(self):
        self.config["agents"]["b"] = self.program(
            "print(json.dumps({'files':{'check.py':'pass'}}))"
        )
        self.assertIn("error", self.call())
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertEqual(self.git("worktree", "list").count(str(self.home)), 1)

    def test_links_never_leave_the_build(self):
        self.config["build"].append(["ln", "-s", "/etc/passwd", "leak"])
        self.config["artifacts"] = ["leak"]
        self.assertIn("error", self.call())
        self.assertFalse(list((self.home / "out-10").iterdir()))
        self.assertIn("error", self.call(11, 11, CHAT_MERGE_ID="10"))

    def test_manual_retry_renews_only_the_repair_budget(self):
        marker = self.home / "reviewed"
        self.config["reviewer"] = self.program(
            f"import pathlib;p=pathlib.Path({str(marker)!r});"
            "print(json.dumps({'approved':p.exists(),'summary':'expected ok'}));p.touch()"
        )
        self.assertIn("error", self.call())
        self.assertIn("error", self.call(11))
        self.assertTrue(self.call(12, CHAT_RETRY="1").get("waiting"))
        calls = (self.home / "calls").read_text().splitlines()
        self.assertEqual(calls.count("repair"), 2)
        self.assertEqual(calls.count("develop"), 2)
        self.assertEqual(calls.count("plan"), 1)

    def test_revision_reuses_previous_code_without_merging_it(self):
        self.config.pop("planner")
        self.config["agents"] = {"dev": self.program(
            "v=request['sources'].get('a.py','');"
            "print(json.dumps({'files':{'a.py':'ok','b.py':'second'+(' ' if v=='ok' else '')}}))"
        )}
        self.assertTrue(self.call().get("waiting"))
        self.assertTrue(self.call(11, 11, CHAT_PARENT_ID="10").get("waiting"))
        self.assertEqual(self.base, self.git("rev-parse", "HEAD"))
        with zipfile.ZipFile(self.home / "out-11/delivery.zip") as archive:
            self.assertEqual(archive.read("source/b.py"), b"second ")
            self.assertNotIn("source/check.py", archive.namelist())

    def test_invalid_review_requires_a_new_structured_verdict(self):
        self.config["reviewer"] = self.program(
            "print(json.dumps({'approved':True,'summary':'ok'}) if 'format_error' in request else 'not JSON')"
        )
        self.assertTrue(self.call().get("waiting"))
        self.config["reviewer"] = self.program("print('not JSON')")
        self.assertIn("error", self.call(11, 11))
        self.assertFalse(list((self.home / "out-11").iterdir()))

    def test_explicit_release_inputs(self):
        self.config["publish_inputs"] = ["check.py"]
        self.assertTrue(self.call().get("waiting"))
        with zipfile.ZipFile(self.home / "out-10/delivery.zip") as archive:
            self.assertEqual(archive.read("source/check.py"), (self.repo / "check.py").read_bytes())
        self.config["publish_inputs"] = ["other.py"]
        self.assertIn("error", self.call(11, 11))
