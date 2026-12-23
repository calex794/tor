"""The quality pilot is isolated from product release and mandatory CI."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]


class QualityAuditWiringTests(unittest.TestCase):
    def test_pilot_is_independent_and_same_repository_only(self):
        workflow = (ROOT / ".github/workflows/tor-quality-audit.yml").read_text()
        self.assertIn("  pull_request:\n    paths:", workflow)
        self.assertIn("  workflow_dispatch:", workflow)
        self.assertIn("permissions:\n  contents: read", workflow)
        self.assertEqual(workflow.count("persist-credentials: false"), 2)
        self.assertEqual(workflow.count(
            "github.event.pull_request.head.repo.full_name == github.repository"), 2)
        self.assertEqual(workflow.count("continue-on-error: true"), 2)
        self.assertIn("tool: [complexity, machete, geiger, squawk]", workflow)
        self.assertIn("fail-fast: false", workflow)
        for forbidden in ("pull_request_target:", "  push:\n", "secrets.",
                          "contents: write", "id-token: write", "--privileged"):
            self.assertNotIn(forbidden, workflow)
        for action in re.findall(r"(?m)^\s*uses: ([^\s]+)", workflow):
            self.assertRegex(action, r"@[0-9a-f]{40}$")
        integration = (ROOT / ".github/workflows/tor-integration.yml").read_text()
        self.assertNotIn("tor-quality-audit", integration)

    def test_static_tools_and_codeql_permissions_are_separate(self):
        workflow = (ROOT / ".github/workflows/tor-quality-audit.yml").read_text()
        inventory, codeql = workflow.split("\n  codeql:\n", 1)
        self.assertNotIn("security-events: write", inventory)
        self.assertNotIn("security-events: write", workflow.split("\njobs:\n", 1)[0])
        self.assertIn("security-events: write", codeql)
        self.assertIn("upload-database: false", codeql)
        self.assertNotIn("actions/upload-artifact", codeql)
        self.assertIn("test_codeql_quality_summary.py", codeql)
        self.assertIn("python3 tools/codeql_quality_summary.py", codeql)
        self.assertIn("steps.codeql-analyze.outputs.db-locations", codeql)
        self.assertIn("steps.codeql-init.outputs.codeql-path", codeql)
        self.assertNotIn("cat ", codeql)
        runner = (ROOT / "tools/quality_audit.py").read_text()
        for required in ('"--network", "none"', '"--read-only"',
                         '"--cap-drop", "ALL"', ":/src:ro", ":/tools:ro",
                         '"--frozen"', '"--locked"', 'git", "archive"'):
            self.assertIn(required, runner)


if __name__ == "__main__":
    unittest.main()
