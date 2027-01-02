"""Exact receiver-chain and lossless raw-report classification tests."""
import importlib.util
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/perf_static"))
try:
    spec = importlib.util.spec_from_file_location(
        "precision_report", ROOT / "tools/perf_static/precision_report.py")
    report = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(report)
finally:
    sys.path.pop(0)

PATH = "crates/a/src/example.rs"


def node(source, text, start=0):
    data = text.encode("utf-8")
    a = source.index(data, start)
    return {"text": text, "range": {"byteOffset": {"start": a, "end": a + len(data)}}}


def hit(source, rule, text, receiver=None, start=0):
    row = {**node(source, text, start), "ruleId": rule,
           "file": "/src/" + PATH, "severity": "warning"}
    if receiver is not None:
        row["metaVariables"] = {"single": {"RECEIVER": node(source, receiver, start)}}
    return row


def raw(source, token, start=0, rule=report.ASYNC, method="bind"):
    offset = source.index(token.encode(), start)
    prefix = source[:offset].decode("utf-8")
    return {"rule_id": rule, "severity": "error", "file_path": "/src/" + PATH,
            "line": prefix.count("\n") + 1, "column": len(prefix.rsplit("\n", 1)[-1]),
            "message": f"Blocking call \x60{method}\x60 inside async function. Use other API."}


class PrecisionTests(unittest.TestCase):
    def test_exact_chain_join_same_line_and_unicode(self):
        source = 'let x = "книга"; sqlx::query("a").bind(1).bind(2); other.bind(3);'.encode()
        query = 'sqlx::query("a")'
        first = query + ".bind(1)"
        second = first + ".bind(2)"
        rows = [
            hit(source, "tor-precision-bind-call", second, first),
            hit(source, "tor-precision-bind-call", "other.bind(3)", "other"),
            hit(source, "tor-precision-bind-call", first, query),
            hit(source, "tor-precision-sqlx-constructor", query),
        ]
        raw_rows = [raw(source, "bind(1)"), raw(source, "bind(2)"), raw(source, "bind(3)")]
        result = report.classify(raw_rows, rows, [], [], {PATH: source})
        self.assertEqual(
            [x["category"] for x in result["findings"]],
            ["sqlx_builder_bind", "sqlx_builder_bind", "unresolved_async"])
        self.assertEqual(result["classified_findings"], len(raw_rows))
        self.assertEqual(result["by_category"]["sqlx_builder_bind"], 2)

    def test_comment_trivia_preserves_exact_chained_receiver(self):
        query = 'sqlx::query("a")'
        first = query + ".bind(1)"
        second = first + " // .bind(fake)\r\n .bind(2)"
        third = second + " /* .bind(fake) /* nested */ */ . /* trivia */ bind /* args */ (3)"
        source = third.encode()
        rows = [
            hit(source, "tor-precision-bind-call", third, second),
            hit(source, "tor-precision-bind-call", second, first),
            hit(source, "tor-precision-bind-call", first, query),
            hit(source, "tor-precision-sqlx-constructor", query),
        ]
        raw_rows = [
            raw(source, "bind(1)"),
            raw(source, "bind(2)"),
            raw(source, "bind /* args */"),
            raw(source, "bind(fake)"),
        ]
        result = report.classify(raw_rows, rows, [], [], {PATH: source})
        self.assertEqual(
            [x["category"] for x in result["findings"]],
            ["sqlx_builder_bind", "sqlx_builder_bind", "sqlx_builder_bind",
             "unresolved_async"])

    def test_bind_trivia_never_skips_another_operation(self):
        for suffix in (
            b" /* never closed .bind(1)", b" // .bind(fake)",
            b".fetch_one().bind(1)", b".binding(1)", b'".bind(1)"',
            b".bind /* never closed",
        ):
            with self.subTest(suffix=suffix):
                self.assertIsNone(report.bind_method_offset(suffix))

    def test_non_builder_receiver_and_alias_are_not_excluded(self):
        source = b'sqlx::query("a").fetch_one(pool).await.unwrap().bind(1); query("a").bind(2);'
        query = 'sqlx::query("a")'
        receiver = query + ".fetch_one(pool).await.unwrap()"
        rows = [hit(source, "tor-precision-sqlx-constructor", query),
                hit(source, "tor-precision-bind-call", receiver + ".bind(1)", receiver),
                hit(source, "tor-precision-bind-call", 'query("a").bind(2)',
                    'query("a")', start=source.index(b';') + 1)]
        result = report.classify(
            [raw(source, "bind(1)"), raw(source, "bind(2)")],
            rows, [], [], {PATH: source})
        self.assertEqual(result["by_category"]["unresolved_async"], 2)
        self.assertEqual(result["by_category"]["sqlx_builder_bind"], 0)

    def test_explicit_std_and_test_scope_are_independent(self):
        source = b"async fn test() { std::thread::sleep(d); cmd.status(); }\n"
        rows = [raw(source, "std::", method="sleep"), raw(source, "status", method="status"),
                raw(source, "status", rule="other-rule", method="status")]
        structural = [hit(source, "tor-blocking-std-in-async", "std::thread::sleep(d)")]
        context = [hit(source, "tor-test-function", source.decode().strip())]
        result = report.classify(rows, [], structural, context, {PATH: source})
        self.assertEqual([x["category"] for x in result["findings"]],
                         ["explicit_std_candidate", "unresolved_async", "other_candidate"])
        self.assertEqual(result["by_scope"], {"explicit_test": 3})
        self.assertEqual([x["raw_index"] for x in result["findings"]], [0, 1, 2])

    def test_malformed_evidence_fails_and_unlocated_warning_is_retained(self):
        source = b'sqlx::query("a").bind(1);'
        query = hit(source, "tor-precision-sqlx-constructor", 'sqlx::query("a")')
        query["text"] = "different"
        with self.assertRaises(ValueError):
            report.classify([], [query], [], [], {PATH: source})
        row = raw(source, "bind")
        row["column"] = 100000
        result = report.classify([row], [], [], [], {PATH: source})
        self.assertEqual(result["by_category"]["unresolved_async"], 1)

    def test_control_and_advisory_workflow(self):
        source = b"call(); // precision:unresolved_async\n"
        row = {"line": 1, "category": "unresolved_async", "rule": report.ASYNC}
        report.check_control({"findings": [row]}, source)
        with self.assertRaises(ValueError):
            report.check_control({"findings": []}, source)
        workflow = (ROOT / ".github/workflows/perf-static-pilot.yml").read_text()
        for value in ("ast-precision-control", "ast-precision-std-control",
                      "ast-precision", "precision_report.py", "precision-control.sha256"):
            self.assertIn(value, workflow)
        self.assertNotIn("--fail-on", workflow)
        self.assertNotIn("pull_request_target:", workflow)


if __name__ == "__main__":
    unittest.main()
