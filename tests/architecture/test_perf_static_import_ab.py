"""Guard the bounded advisory import A/B contract."""
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]


class PerfStaticImportABTests(unittest.TestCase):
    def test_isolated_benchmark_contract(self):
        workflow = (ROOT / ".github/workflows/perf-static-import-ab.yml").read_text()
        for value in ("contents: read", "postgres:18", "127.0.0.1",
                      "BASE_SHA:", "FINAL_SHA:", "RESERVE_SHA:",
                      "path: baseline", "path: finalization", "path: reservation",
                      "persist-credentials: false", "always() && !cancelled()"):
            self.assertIn(value, workflow)
        for value in ("contents: write", "pull_request_target:", "secrets.", "  push:"):
            self.assertNotIn(value, workflow)
        runner = ROOT / "tools/perf_static_bench/run_import_ab.sh"
        subprocess.run(["bash", "-n", str(runner)], check=True)
        for value in ("--release --locked", "pg_stat_statements_reset()",
                      "TEMPLATE tor_ci_seed", "max_connections",):
            if value == "max_connections":
                self.assertIn(".max_connections(1)",
                              (runner.parent / "import_ab.rs").read_text())
            else:
                self.assertIn(value, runner.read_text())
        self.assertIn("for trial in 1 2 3 4", runner.read_text())


if __name__ == "__main__":
    unittest.main()
