"""The expensive SEO sample must not authorize or duplicate regular CI."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from seo_capacity_plan import (WEEKLY_CRON, WORKFLOW_REF, choose_max_tier,
                               scheduled_creation)


class SeoCapacityTest(unittest.TestCase):
    def test_schedule_and_manual_share_the_same_isolated_tier(self):
        workflow = (ROOT / ".github/workflows/tor-seo-capacity.yml").read_text()
        action = (ROOT / ".github/actions/seo-capacity-tier/action.yml").read_text()
        self.assertIn("  workflow_dispatch:\n", workflow)
        self.assertIn(f"  schedule:\n    - cron: '{WEEKLY_CRON}'\n", workflow)
        for trigger in ("push", "pull_request", "issue_comment",
                        "workflow_run", "workflow_call", "repository_dispatch"):
            self.assertNotIn(f"  {trigger}:", workflow)
        self.assertIn("EXPECTED_SHA: ${{ inputs.expected_sha || github.sha }}", workflow)
        self.assertIn("cancel-in-progress: false", workflow)
        self.assertEqual(workflow.count("runs-on: ubuntu-26.04"), 3)
        self.assertEqual(workflow.count("uses: ./.github/actions/seo-capacity-tier"), 3)
        self.assertEqual(workflow.count("persist-credentials: false"), 4)
        self.assertIn("contents: read", workflow)
        self.assertEqual(workflow.count("actions: read"), 1)
        self.assertIn("run: python3 tools/seo_capacity_plan.py", workflow)
        self.assertIn("tools/check_one_click_release_ci.py", workflow)
        self.assertIn("--timeout-seconds 1200 --pinned-main", workflow)
        for forbidden in ("secrets.", "ci-required", "tor-one-click-release",
                          "actions: write", "contents: write", "continue-on-error:"):
            self.assertNotIn(forbidden, workflow + action)
        self.assertIn("TOR_INDEXNOW_ENABLED: '0'", workflow)
        self.assertIn("TOR_INDEXNOW_SEND_ENABLED: '0'", workflow)
        self.assertIn("needs: [plan, seo-capacity]\n", workflow)
        self.assertIn("needs.seo-capacity.result == 'success'", workflow)
        self.assertIn("needs: [plan, seo-capacity-million]\n", workflow)
        self.assertIn("needs.seo-capacity-million.result == 'success'", workflow)
        five = workflow.split("  seo-capacity-five-million:\n", 1)[1]
        self.assertIn("github.event_name == 'workflow_dispatch'", five)
        for snippet in ("bash tools/seo_capacity_ci.sh admit", "bash tools/seo_capacity_ci.sh run",
                        "bash tools/ci_native_pg18.sh start",
                        "bash tools/ci_paid_e2e_prepare_pg.sh",
                        "bash tools/ci_paid_e2e_start_minio.sh",
                        "steps.admit.outcome == 'success'", "retention-days: 90"):
            self.assertIn(snippet, action)

    def test_managed_soak_is_isolated_and_not_an_ordinary_pr_job(self):
        harness = (ROOT / "tools/seo_capacity_ci.sh").read_text()
        workflow = (ROOT / ".github/workflows/tor-seo-capacity.yml").read_text()
        fixture = (ROOT / "crates/web/tests/drop_04d_worker_pg_minio/seo_worker_soak.rs").read_text()
        sample = (ROOT / "crates/web/tests/drop_04d_worker_pg_minio/seo_worker_sample.rs").read_text()
        self.assertIn('if [[ "$SEO_CAPACITY_CHAPTERS" == 200000 ]]; then soak=1; fi', harness)
        self.assertIn('TOR_SEO_MANAGED_SOAK="$soak"', harness)
        self.assertIn('SEO_MANAGED_SOAK_PASS seconds=600', harness)
        self.assertIn("timeout-minutes: 65", workflow)
        self.assertIn('std::env::var("TOR_SEO_MANAGED_SOAK")', sample)
        for fragment in ('"GITHUB_ACTIONS", "true"', '"RUNNER_ENVIRONMENT", "github-hosted"',
                         WORKFLOW_REF, 'postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_test',
                         'pg_terminate_backend(pid)', 'usename=current_user',
                         'datname=current_database()', 'chapter_runtime::start',
                         'const PHASE_SECONDS: u64 = 300;'):
            self.assertIn(fragment, fixture)
        self.assertNotIn("TOR_SEO_MANAGED_SOAK",
                         (ROOT / ".github/workflows/tor-integration.yml").read_text())

    def test_calendar_is_anchored_to_the_original_sunday(self):
        for timestamp, expected in (
            ("2027-01-03T00:23:00Z", "1000000"),
            ("2027-01-04T00:23:00Z", "1000000"),
            ("2027-01-10T00:23:00Z", "200000"),
            ("2027-02-01T00:23:00Z", "200000"),
            ("2027-02-07T00:23:00Z", "1000000"),
        ):
            with self.subTest(timestamp=timestamp):
                self.assertEqual(choose_max_tier("schedule", "", WEEKLY_CRON, timestamp),
                                 expected)
        for tier in ("200000", "1000000", "5000000"):
            self.assertEqual(choose_max_tier("workflow_dispatch", tier), tier)
        for args in (("schedule", "5000000", WEEKLY_CRON, "2027-01-03T00:23:00Z"),
                     ("schedule", "", "unexpected", "2027-01-03T00:23:00Z"),
                     ("schedule", "", WEEKLY_CRON, "2027-01-03T00:23:00"),
                     ("push", "200000"), ("workflow_dispatch", "0")):
            with self.subTest(args=args), self.assertRaises(ValueError):
                choose_max_tier(*args)

    def test_scheduled_run_metadata_must_match_exact_sha(self):
        sha = "a" * 40

        class FakeAPI:
            def __init__(self, value):
                self.value = value

            def get(self, path):
                if path != "/repos/calex794/tor/actions/runs/42":
                    raise AssertionError(path)
                return self.value

        valid = dict(id=42, event="schedule", head_branch="main", head_sha=sha,
                     created_at="2027-01-03T00:23:00Z")
        self.assertEqual(scheduled_creation(FakeAPI(valid), "42", sha), valid["created_at"])
        for key, wrong in (("id", 43), ("event", "workflow_dispatch"),
                           ("head_branch", "other"), ("head_sha", "b" * 40)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                scheduled_creation(FakeAPI({**valid, key: wrong}), "42", sha)

    def test_guard_refuses_without_disposable_environment(self):
        script = ROOT / "tools/seo_capacity_ci.sh"
        result = subprocess.run(
            ["bash", str(script), "admit"],
            env={"PATH": os.environ.get("PATH", "/usr/bin:/bin")},
            cwd=ROOT, capture_output=True, text=True, timeout=5,
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("REFUSE:", result.stderr)
        source = script.read_text()
        for fragment in (
            "== refs/heads/main", "== github-hosted", WORKFLOW_REF,
            'git rev-parse HEAD', 'git diff --quiet HEAD --',
            '== http://127.0.0.1:9000', 'TOR_INDEXNOW_SEND_ENABLED:-} == 0',
            'ALTER DATABASE tor_ci RENAME TO tor_test',
            '--exact --ignored --test-threads=1 --show-output',
            'SEO_MIXED_LATENCY', 'SEO_CAPACITY_SAMPLE_PASS',
        ):
            self.assertIn(fragment, source)
        self.assertNotIn("record-foundation", source)
        self.assertNotIn("record-paid-lane", source)

    def test_shell_guard_allows_only_approved_event_tier_and_sha(self):
        script = ROOT / "tools/seo_capacity_ci.sh"
        with tempfile.TemporaryDirectory() as root:
            subprocess.run(["git", "init", "-q", root], check=True)
            subprocess.run(["git", "-C", root, "-c", "user.name=CI", "-c",
                            "user.email=ci@example.invalid", "commit", "-q",
                            "--allow-empty", "-m", "fixture"], check=True)
            sha = subprocess.check_output(["git", "-C", root, "rev-parse", "HEAD"],
                                          text=True).strip()
            env = dict(PATH=os.environ.get("PATH", "/usr/bin:/bin"),
                       GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted",
                       RUNNER_OS="Linux", GITHUB_REPOSITORY="calex794/tor",
                       GITHUB_WORKFLOW_REF=WORKFLOW_REF, GITHUB_REF="refs/heads/main",
                       EXPECTED_SHA=sha, GITHUB_SHA=sha, RUNNER_TEMP=root,
                       PGHOST="127.0.0.1", PGPORT="5432", PGUSER="postgres",
                       PGDATABASE="postgres", PGPASSWORD="tor-ci-postgres",
                       TEST_DATABASE_URL="postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
                       MIGRATOR_URL="postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci",
                       TOR_TEST_S3_ENDPOINT="http://127.0.0.1:9000",
                       TOR_TEST_S3_ACCESS_KEY="tor-chapter-ci-user",
                       TOR_TEST_S3_SECRET_KEY="tor-chapter-ci-secret-only",
                       TOR_INDEXNOW_ENABLED="0", TOR_INDEXNOW_SEND_ENABLED="0",
                       TOR_INDEXNOW_KEY="", GITHUB_EVENT_NAME="schedule",
                       SEO_CAPACITY_CHAPTERS="200000")
            for override, allowed in (
                ({}, True),
                ({"SEO_CAPACITY_CHAPTERS": "1000000"}, True),
                ({"SEO_CAPACITY_CHAPTERS": "5000000"}, False),
                ({"GITHUB_EVENT_NAME": "workflow_dispatch",
                  "SEO_CAPACITY_CHAPTERS": "5000000"}, True),
                ({"GITHUB_EVENT_NAME": "push"}, False),
                ({"GITHUB_REPOSITORY": "other/repo"}, False),
                ({"GITHUB_WORKFLOW_REF": "other"}, False),
                ({"EXPECTED_SHA": "a" * 40, "GITHUB_SHA": "a" * 40}, False),
                ({"TOR_INDEXNOW_SEND_ENABLED": "1"}, False),
            ):
                with self.subTest(override=override):
                    result = subprocess.run(
                        ["bash", str(script), "admit"], env={**env, **override},
                        cwd=root, capture_output=True, text=True, timeout=5,
                    )
                    self.assertEqual(result.returncode, 0 if allowed else 2, result.stderr)


if __name__ == "__main__":
    unittest.main()
