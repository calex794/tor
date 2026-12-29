"""Offline policy and actual subprocess supervision; never call GitHub."""
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import ci_smart_abort as abort


def job(name, conclusion="failure", status="completed", **extra):
    return dict(name=name, conclusion=conclusion, status=status,
                run_id=123, run_attempt=2, **extra)


def failed(*jobs):
    return abort.failed_suites(dict(jobs=list(jobs), total_count=len(jobs)), 123, 2)


class SmartAbortTests(unittest.TestCase):
    def test_only_exact_completed_mandatory_jobs(self):
        self.assertEqual(failed(job("demo (tests)"), job("demo (release)"),
                                job("postgres-runtime (reading)", "timed_out"),
                                job("reader-browser", "success"),
                                job("crypto", "failure", "in_progress"),
                                job("visual", "cancelled"), job("image", "skipped"),
                                job("paid-private-e2e (paid)"), job("sealed-remote-copy"),
                                job("purchased-v1-recovery"), job("s3-cover-build"),
                                job("unknown")),
                         {"rust", "postgres"})

    def test_threshold_counts_distinct_suites(self):
        self.assertFalse(abort.should_abort({"rust", "postgres"}))
        self.assertTrue(abort.should_abort({"rust", "postgres", "reader_browser"}))
        for suite in abort.CRITICAL:
            self.assertTrue(abort.should_abort({suite}))

    def test_wrong_attempt_and_partial_inventory_do_not_abort(self):
        for payload in ({"jobs": [job("crypto")], "total_count": 2},
                        {"jobs": [{**job("crypto"), "run_attempt": 1}], "total_count": 1},
                        {"jobs": [{**job("crypto"), "run_id": 9}], "total_count": 1},
                        {"jobs": [None], "total_count": 1}, {}):
            with self.subTest(payload=payload), self.assertRaises(ValueError):
                abort.failed_suites(payload, 123, 2)

    def test_scope_and_diagnostic_modes(self):
        env = dict(GITHUB_ACTIONS="true", GITHUB_WORKFLOW="TOR integration CI",
                   GITHUB_JOB="paid-private-e2e", TOR_PAID_E2E_LANE="paid",
                   GITHUB_EVENT_NAME="pull_request",
                   GITHUB_HEAD_REF="normal-pr", GITHUB_REPOSITORY="calex794/tor",
                   GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="2")
        self.assertTrue(abort.enabled(env))
        self.assertEqual(abort.scope(env), ("calex794/tor", 123, 2))
        for key, value in (("GITHUB_EVENT_NAME", "push"), ("GITHUB_EVENT_NAME", "schedule"),
                           ("GITHUB_EVENT_NAME", "workflow_dispatch"),
                           ("TOR_PAID_E2E_LANE", "free"), ("TOR_PAID_E2E_LANE", "import"),
                           ("GITHUB_WORKFLOW", "other"), ("GITHUB_JOB", "other"),
                           ("TOR_CI_DROP_U_READER_LOAD", "1"),
                           ("GITHUB_HEAD_REF", "test/full-100k"),
                           ("GITHUB_HEAD_REF", "test-coverage-probe"),
                           ("GITHUB_HEAD_REF", "test/drop-u-scale-reader-probe"),
                           ("GITHUB_HEAD_REF", "test/drop-u-release-consolidated-x"),
                           ("GITHUB_HEAD_REF", "test/ci-diagnostics-probe"),
                           ("GITHUB_HEAD_REF", "test/drop-u-scale-million-probe")):
            with self.subTest(key=key, value=value):
                self.assertFalse(abort.enabled({**env, key: value}))
        for key, value in (("GITHUB_REPOSITORY", "../bad/extra"),
                           ("GITHUB_RUN_ID", "0"), ("GITHUB_RUN_ATTEMPT", "0")):
            with self.assertRaises(ValueError):
                abort.scope({**env, key: value})

    def test_heavy_targets_and_full_diagnostics(self):
        env = dict(GITHUB_ACTIONS="true", GITHUB_WORKFLOW="TOR integration CI",
                   GITHUB_EVENT_NAME="pull_request", GITHUB_HEAD_REF="normal-pr")
        for name in abort.HEAVY_JOBS:
            with self.subTest(job=name):
                current = {**env, "GITHUB_JOB": name}
                self.assertEqual(abort.target(current), name)
                self.assertTrue(abort.enabled(current))
                for event in ("push", "schedule", "workflow_dispatch"):
                    self.assertFalse(abort.enabled({**current, "GITHUB_EVENT_NAME": event}))
                self.assertFalse(abort.enabled({**current, "GITHUB_HEAD_REF": "ci-diagnostics-test"}))
        self.assertIsNone(abort.target(env))
        self.assertFalse(abort.enabled({**env, "GITHUB_JOB": "s3-provider"}))
        self.assertIn("s3-cover-build", abort.HEAVY_JOBS)
        self.assertFalse(abort.should_abort(failed(job("s3-cover-build"),
                                                 job("demo (tests)"), job("image"))))

    def test_api_outage_backs_off_without_stopping_the_child(self):
        process = Mock()
        process.poll.side_effect = [None, None, None]
        process.wait.side_effect = [abort.subprocess.TimeoutExpired("test", 60), 0]
        poll = Mock(side_effect=[OSError("outage"), set()])
        with patch.object(abort.subprocess, "Popen", return_value=process):
            self.assertEqual(abort.supervise(["test"], poll, {}, interval=20), 0)
        self.assertEqual([call.kwargs["timeout"] for call in process.wait.call_args_list], [60, 20])
        self.assertEqual(poll.call_count, 2)

    def test_manual_shell_keeps_status_and_does_not_pass_token(self):
        env = {**os.environ, abort.TOKEN_ENV: "fake", "GITHUB_EVENT_NAME": "workflow_dispatch",
               "GITHUB_JOB": "sealed-remote-copy"}
        script = "test -z \"$TOR_CI_SMART_ABORT_TOKEN\" && exit 19"
        result = abort.subprocess.run([sys.executable, str(ROOT / "tools/ci_smart_abort.py"),
                                       "bash", "-e", "-c", script], env=env, check=False)
        self.assertEqual(result.returncode, 19)

    def test_green_and_real_child_failure_are_preserved(self):
        for code in (0, 17):
            with self.subTest(code=code):
                result = abort.supervise([sys.executable, "-c", f"raise SystemExit({code})"],
                                         lambda: set(), os.environ, interval=0.01)
                self.assertEqual(result, code)

    def test_api_unavailable_does_not_skip_and_token_is_removed(self):
        def unavailable():
            raise OSError("simulated API outage")
        code = "import os; assert 'TOR_CI_SMART_ABORT_TOKEN' not in os.environ"
        env = {**os.environ, abort.TOKEN_ENV: "fake-test-token"}
        self.assertEqual(abort.supervise([sys.executable, "-c", code], unavailable,
                                         env, interval=0.01), 0)

    def test_running_group_is_stopped_and_never_green(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            heartbeat = root / "heartbeat"
            child = ("import pathlib,signal,sys,time; "
                     "signal.signal(signal.SIGTERM,signal.SIG_IGN); "
                     "p=pathlib.Path(sys.argv[1]); "
                     "exec('while True:\\n p.write_text(str(time.monotonic()))\\n time.sleep(.02)')")
            parent = ("import subprocess,sys,time; "
                      "subprocess.Popen([sys.executable,'-c',sys.argv[1],sys.argv[2]]); "
                      "time.sleep(30)")
            def poll():
                return {"rust", "postgres", "reader_browser"} if heartbeat.exists() else set()
            started = time.monotonic()
            result = abort.supervise([sys.executable, "-c", parent, child, str(heartbeat)],
                                     poll, os.environ, interval=0.02, grace=0.1)
            self.assertEqual(result, abort.ABORT_CODE)
            self.assertLess(time.monotonic() - started, 5)
            self.assertTrue(heartbeat.exists())
            before = heartbeat.read_text()
            time.sleep(0.15)
            self.assertEqual(heartbeat.read_text(), before)

    def test_api_polls_exact_run_attempt_and_disallows_redirect(self):
        with patch.object(abort, "build_opener") as builder:
            stream = builder.return_value.open.return_value.__enter__.return_value
            stream.read.return_value = b'{"total_count":0,"jobs":[]}'
            self.assertEqual(abort.api_poll("fake", "calex794/tor", 123, 2), set())
            request = builder.return_value.open.call_args.args[0]
            self.assertEqual(request.full_url, "https://api.github.com/repos/calex794/tor/"
                             "actions/runs/123/attempts/2/jobs?per_page=100")
            self.assertEqual(builder.return_value.open.call_args.kwargs["timeout"], 5)
            self.assertIsInstance(builder.call_args.args[0], abort.NoRedirect)


if __name__ == "__main__":
    unittest.main()
