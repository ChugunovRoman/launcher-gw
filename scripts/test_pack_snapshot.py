"""Offline checks for the GitHub handoff. No credentials or network needed."""
import base64
import importlib.util
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch


path = Path(__file__).resolve().parents[1] / "src-tauri/src/service/pack_snapshot.py"
spec = importlib.util.spec_from_file_location("pack_snapshot", path)
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


class CredentialTests(unittest.TestCase):
    def test_only_gh_receives_token_and_errors_are_redacted(self):
        failed = SimpleNamespace(returncode=1, stderr=b"denied: fake-token")
        with patch.object(worker, "_github_token", "fake-token"), patch.object(worker.subprocess, "run", return_value=failed) as run:
            with self.assertRaisesRegex(RuntimeError, r"^denied: \[redacted\]$"):
                worker.gh("api", "user")
            self.assertEqual(run.call_args.kwargs["env"]["GH_TOKEN"], "fake-token")
            self.assertNotIn("fake-token", str(run.call_args.args))

    def test_fallback_preserves_cli_login(self):
        ok = SimpleNamespace(returncode=0, stdout=b"ok")
        with patch.dict(worker.os.environ, {"GH_TOKEN": "cli-token"}), patch.object(worker.subprocess, "run", return_value=ok) as run:
            self.assertEqual(worker.gh("api", "user"), b"ok")
            self.assertEqual(run.call_args.kwargs["env"]["GH_TOKEN"], "cli-token")


class PublishTests(unittest.TestCase):
    tag = "0.5.5-patch6"

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.job = Path(tmp.name) / ("1" * 64)
        self.job.mkdir()
        for name in worker.NAMES:
            (self.job / name).write_bytes(name.encode())
        self.hashes = [worker.digest(self.job / name) for name in worker.NAMES]
        meta = {"tag": self.tag, "hashes": self.hashes}
        (self.job / "snapshot.json").write_text(json.dumps(meta))
        self.line = f"{self.tag} = 2026-12-27, " + ", ".join(self.hashes)
        self.index = ""
        self.release = None
        self.calls = []
        self.timeout = False
        gametag = SimpleNamespace(is_tag=lambda tag: tag == self.tag,
                                  same=lambda a, b: a.lower().lstrip("v") == b.lower().lstrip("v"))
        for mock in (patch.object(worker, "gh", self.gh),
                     patch.object(worker, "load_builder", return_value=(None, gametag, None)),
                     patch.object(worker.time, "sleep")):
            mock.start()
            self.addCleanup(mock.stop)

    def gh(self, *args, missing=False):
        if args[0] == "api":
            if "contents/game_releases.ltx?ref=master" in args[1]:
                content = "[releases]\n" + self.index
                return json.dumps({"content": base64.b64encode(content.encode()).decode()})
            if "actions/workflows/register-snapshot.yml" in args[1]:
                return '{"state":"active"}'
            if "/releases/tags/" in args[1]:
                self.assertTrue(missing)
                return None if self.release is None else json.dumps(self.release)
            self.fail(args)
        self.calls.append(args)
        if args[:2] == ("workflow", "run") and not self.timeout:
            self.index = self.line

    def test_create_dispatch_and_repeat(self):
        worker.publish(self.job)
        worker.publish(self.job)
        create, dispatch = self.calls
        self.assertEqual(create[:5], ("release", "create", self.tag, "--repo", worker.REPO))
        self.assertEqual(create[-2:], tuple(str(self.job / n) for n in worker.NAMES))
        self.assertEqual(dispatch[:7], ("workflow", "run", "register-snapshot.yml", "--repo",
                                      worker.INDEX, "--ref", "master"))
        self.assertIn("snapshot_sha=" + self.hashes[0], dispatch)
        self.assertIn("texts_sha=" + self.hashes[1], dispatch)

    def test_retry_uploads_only_missing_asset(self):
        self.release = {"draft": False, "assets": [
            {"name": worker.NAMES[0], "digest": "sha256:" + self.hashes[0]}]}
        worker.publish(self.job)
        upload, dispatch = self.calls
        self.assertEqual(upload, ("release", "upload", self.tag, "--repo", worker.REPO,
                                  str(self.job / worker.NAMES[1])))
        self.assertEqual(dispatch[:2], ("workflow", "run"))

    def test_remote_conflict_draft_and_alias(self):
        for release in [{"draft": True},
                        {"draft": False, "assets": [{"name": worker.NAMES[1], "digest": "sha256:other"}]}]:
            self.release = release
            with self.assertRaises(ValueError):
                worker.publish(self.job)
        for line in ["v" + self.line, self.line.replace(self.hashes[0], "a" * 64)]:
            self.index = line
            with self.assertRaises(ValueError):
                worker.publish(self.job)
        self.assertEqual(self.calls, [])

    def test_local_corruption(self):
        (self.job / worker.NAMES[0]).write_bytes(b"edited")
        with self.assertRaises(ValueError):
            worker.publish(self.job)
        self.assertEqual(self.calls, [])

    def test_timeout_and_late_registration(self):
        self.timeout = True
        with self.assertRaisesRegex(RuntimeError, "register-snapshot"):
            worker.publish(self.job)
        self.index = self.line
        worker.publish(self.job)
        self.assertEqual(len(self.calls), 2)


if __name__ == "__main__":
    unittest.main()
