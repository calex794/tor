"""Offline exercise of real import profile selection and worker command wiring."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
GATE = ROOT / "tools/verify_ci_gate.py"
WORKER = ROOT / "tools/drop_04d_worker_ci.sh"


class CIImportProfileTests(unittest.TestCase):
    def invoke_worker(self, event):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            trace = root / "trace"
            for name in ("psql", "cargo"):
                stub = root / name
                stub.write_text(
                    '#!/bin/bash\n'
                    'printf "%s %s %s\\n" "${0##*/}" "${TOR_DROP_LOAD_CHAPTERS:-}" "$*" >> "$TRACE"\n'
                )
                stub.chmod(0o700)
            env = dict(os.environ, PATH=temp + ":/usr/bin:/bin",
                       GITHUB_ACTIONS="true", PGHOST="127.0.0.1",
                       PGUSER="postgres", PGDATABASE="postgres",
                       TEST_DATABASE_URL="postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
                       MIGRATOR_URL="postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci",
                       TOR_TEST_S3_ENDPOINT="http://127.0.0.1:9000",
                       TOR_DROP_LOAD_CHAPTERS="1", TRACE=str(trace))
            if event is None:
                env.pop("GITHUB_EVENT_NAME", None)
            else:
                env["GITHUB_EVENT_NAME"] = event
            result = subprocess.run(["/bin/bash", str(WORKER)], cwd=ROOT, env=env,
                                    capture_output=True, text=True, timeout=15)
            return result, trace.read_text().splitlines() if trace.exists() else []

    def test_only_pr_uses_25k_and_full_events_keep_100k(self):
        for event, chapters in (("pull_request", 25000), ("push", 100000),
                                ("schedule", 100000), ("workflow_dispatch", 100000)):
            with self.subTest(event=event):
                result, calls = self.invoke_worker(event)
                self.assertEqual(result.returncode, 0, result.stderr)
                cargo = [line for line in calls if line.startswith("cargo ")]
                self.assertEqual(len(cargo), 5)
                self.assertIn("free_import_transport_pg", cargo[1])
                self.assertIn("--skip drop_04d_100k_bounded_worker_import", cargo[2])
                self.assertIn("drop_04e_worker_faults", cargo[3])
                self.assertTrue(cargo[4].startswith(f"cargo {chapters} "))
                self.assertIn("drop_04d_100k_bounded_worker_import", cargo[4])
                self.assertNotIn("--skip", cargo[4])

    def test_missing_or_unknown_event_refused_before_any_pg_or_cargo(self):
        for event in (None, "", "pull_request_target", "merge_group"):
            with self.subTest(event=event):
                result, calls = self.invoke_worker(event)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(calls, [])

    def test_cli_has_no_external_load_override(self):
        for event, chapters in (("pull_request", "25000"), ("push", "100000")):
            result = subprocess.run([sys.executable, str(GATE), "import-load-chapters"],
                                    env=dict(os.environ, GITHUB_EVENT_NAME=event,
                                             TOR_DROP_LOAD_CHAPTERS="1"),
                                    capture_output=True, text=True, check=True, timeout=15)
            self.assertEqual(result.stdout.strip(), chapters)
