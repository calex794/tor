"""The expensive SEO sample must not authorize or duplicate regular CI."""
import os
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]


class SeoCapacityTest(unittest.TestCase):
    def test_only_manual_single_hosted_job_with_exact_sha(self):
        workflow = (ROOT / ".github/workflows/tor-seo-capacity.yml").read_text()
        self.assertIn("  workflow_dispatch:\n", workflow)
        for trigger in ("push", "pull_request", "schedule", "issue_comment",
                        "workflow_run", "workflow_call", "repository_dispatch"):
            self.assertNotIn(f"  {trigger}:", workflow)
        self.assertIn("  seo-capacity:\n", workflow)
        self.assertIn("runs-on: ubuntu-26.04", workflow)
        self.assertIn("contents: read", workflow)
        self.assertIn("persist-credentials: false", workflow)
        self.assertNotIn("secrets.", workflow)
        self.assertNotIn("ci-required", workflow)
        self.assertNotIn("tor-one-click-release", workflow)
        self.assertIn("TOR_INDEXNOW_ENABLED: '0'", workflow)
        self.assertIn("TOR_INDEXNOW_SEND_ENABLED: '0'", workflow)
        self.assertIn("bash tools/seo_capacity_ci.sh admit", workflow)
        self.assertIn("bash tools/seo_capacity_ci.sh run", workflow)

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
            "== workflow_dispatch", "== refs/heads/main", "== github-hosted",
            'git rev-parse HEAD', 'git diff --quiet HEAD --',
            '== http://127.0.0.1:9000', 'TOR_INDEXNOW_SEND_ENABLED:-} == 0',
            'ALTER DATABASE tor_ci RENAME TO tor_test',
            '--exact --ignored --test-threads=1 --show-output',
            'SEO_MIXED_LATENCY', 'SEO_CAPACITY_SAMPLE_PASS',
        ):
            self.assertIn(fragment, source)
        self.assertNotIn("record-foundation", source)
        self.assertNotIn("record-paid-lane", source)


if __name__ == "__main__":
    unittest.main()
