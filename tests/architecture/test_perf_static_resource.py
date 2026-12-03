"""Focused scope/liveness contract, using synthetic AST label shapes."""
import importlib.util
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
TOOLS = ROOT / "tools/perf_static"
sys.path.insert(0, str(TOOLS))
try:
    spec = importlib.util.spec_from_file_location("resource_report", TOOLS / "resource_report.py")
    report = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(report)
finally:
    sys.path.remove(str(TOOLS))

PATH = "/src/crates/a/src/example.rs"


def label(text, start, end):
    return {"style": "secondary", "text": text,
            "range": {"byteOffset": {"start": start, "end": end}}}


def row(rule, text, start, end, block=(0, 1000), labels=()):
    return {
        "ruleId": rule, "file": PATH, "text": text,
        "range": {"byteOffset": {"start": start, "end": end},
                  "start": {"line": start // 10}},
        "labels": [label("{ block }", *block), *labels],
    }


def acquire(name="tx", start=10, value="pool.begin().await.unwrap()", block=(0, 1000)):
    return row("tor-resource-binding", f"let {name} = {value};", start, start + 40,
               block=block, labels=[label(value, start + 10, start + 39)])


def await_(text, start, block=(0, 1000)):
    return row("tor-resource-await", text, start, start + 10, block=block)


def release(text, start, block=(0, 1000)):
    return row("tor-resource-release", text, start, start + 10, block=block)


class ResourceTests(unittest.TestCase):
    def test_release_and_nested_block(self):
        tx = acquire()
        before = await_("pool.begin().await", 20)
        normal_sql = await_("sqlx::query(\"SELECT 1\").execute(&mut tx).await", 60)
        nested_release = release("tx.commit().await?;", 80, (75, 95))
        remote = await_("store.get_verified(&object).await", 110)
        committed = release("tx.commit().await?;", 140)
        later = await_("store.get_verified(&object).await", 160)
        nested_await = await_("store.get_verified(&object).await", 180, (175, 200))
        rows = [tx, before, normal_sql, nested_release, remote, committed, later, nested_await]
        findings = report.analyze(rows, [])
        self.assertEqual(len(findings), 1)
        self.assertEqual(findings[0]["effect"], "external_like")
        self.assertEqual(findings[0]["await_line"], 12)

    def test_lock_checkout_offload_and_test_classification(self):
        guard = acquire("guard", value="lock.lock().unwrap()")
        waited = await_("work().await", 60)
        dropped = release("drop(guard);", 80)
        later = await_("work().await", 100)
        test = row("tor-test-module", "mod tests {}", 0, 200, block=(-1, 1001))
        findings = report.analyze([guard, waited, dropped, later], [test])
        self.assertEqual(len(findings), 1)
        self.assertEqual(findings[0]["resource"], "sync_lock_like")
        self.assertEqual(findings[0]["category"], "explicit_test")
        tx = acquire()
        self.assertEqual(report.analyze([tx, await_("pool.acquire().await", 60)], [])[0]["effect"],
                         "another_checkout_like")
        self.assertEqual(report.analyze(
            [tx, await_("tokio::task::spawn_blocking(|| compute()).await", 60)], []
        )[0]["effect"], "blocking_offload")

    def test_workflow_and_rule_inventory(self):
        workflow = (ROOT / ".github/workflows/perf-static-pilot.yml").read_text()
        for value in ("ast-resource-control", "ast_scan ast-resource ",
                      "ast_scan ast-resource-base", "resource_report.py",
                      "resource.yml", "resource.rs"):
            self.assertIn(value, workflow)
        rules = (TOOLS / "resource.yml").read_text()
        self.assertEqual(rules.count("severity: warning"), len(report.RULES))
        for rule in report.RULES:
            self.assertEqual(rules.count(f"id: {rule}\n"), 1)
        self.assertNotIn("\nfix:", rules)
        self.assertEqual(len(report.CONTROL_PAIRS), 6)


if __name__ == "__main__":
    unittest.main()
