"""Offline guards for the isolated Schemathesis runner and its CI wiring."""
import copy
import json
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from api_fuzz_schemathesis import CHECKS, PIN, SCHEMA, command, validate_origin, validate_schema


class ApiFuzzSchemaTests(unittest.TestCase):
    def test_only_exact_loopback_origin_is_allowed(self):
        validate_origin("http://127.0.0.1:3098")
        for value in (
            "https://127.0.0.1:3098",
            "http://localhost:3098",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:3098/",
            "http://127.0.0.1:3098?x=1",
            "http://127.0.0.1:3098#fragment",
            "http://name@127.0.0.1:3098",
            "http://example.invalid:3098",
        ):
            with self.subTest(value=value), self.assertRaises(ValueError):
                validate_origin(value)

    def test_schema_cannot_expand_or_redirect_the_campaign(self):
        original = json.loads(SCHEMA.read_text(encoding="utf-8"))
        validate_schema(original)
        for key, value in (
            ("servers", [{"url": "https://example.invalid"}]),
            ("$ref", "https://example.invalid/schema"),
            ("callbacks", {}),
            ("links", {}),
        ):
            spec = copy.deepcopy(original)
            spec["paths"]["/api/v1/books"]["get"][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                validate_schema(spec)
        spec = copy.deepcopy(original)
        spec["paths"]["/api/v1/books"]["post"] = {}
        with self.assertRaises(ValueError):
            validate_schema(spec)
        spec = copy.deepcopy(original)
        spec["paths"]["/api/v1/other"] = {"get": {}}
        with self.assertRaises(ValueError):
            validate_schema(spec)

    def test_command_is_bounded_and_contract_checks_are_explicit(self):
        args = command(Path("/fixture/bin/schemathesis"), "http://127.0.0.1:3098")
        for flag, value in (
            ("--phases", "fuzzing"), ("--mode", "all"), ("--workers", "1"),
            ("--max-examples", "128"), ("--seed", "1414484550"),
            ("--checks", CHECKS), ("--max-redirects", "0"),
            ("--request-timeout", "5"), ("--request-retries", "0"),
        ):
            self.assertEqual(args[args.index(flag) + 1], value)
        self.assertIn("not_a_server_error", CHECKS)
        self.assertIn("response_schema_conformance", CHECKS)

    def test_both_existing_pg_workflows_install_and_run_the_pinned_tool(self):
        requirements = (ROOT / "tools/api_fuzz_requirements.txt").read_text()
        self.assertEqual(requirements.strip(), f"schemathesis=={PIN}")
        name = "      - name: Install pinned public API schema fuzzer (isolated PG only)\n"
        for filename in ("tor-integration.yml", "tor-pg-runtime.yml"):
            source = (ROOT / ".github/workflows" / filename).read_text()
            self.assertEqual(source.count(name), 1)
            step = source.split(name, 1)[1].split("\n      - name:", 1)[0]
            self.assertIn("matrix.shard == 'commerce'", step)
            self.assertIn("python3 -m venv", step)
            self.assertIn("tools/api_fuzz_requirements.txt", step)
            self.assertIn("TOR_API_FUZZ_PYTHON=", step)
            self.assertNotIn("continue-on-error", step)
            self.assertLess(source.index(name), source.index("      - name: Database and HTTP integration\n"))
        script = (ROOT / "tools/ci_pg_runtime_acceptance.sh").read_text()
        self.assertEqual(script.count(
            "cargo test -p tor-web --test catalog_pagination_http_pg -- --ignored --test-threads=1 --show-output"
        ), 1)
        source = (ROOT / "crates/web/tests/catalog_pagination_http_pg/fuzz.rs").read_text()
        self.assertIn("async fn api_fuzz_public_pg_schema()", source)
        self.assertIn('expect("pinned fuzz Python")', source)
        self.assertIn('assert!(result.success(), "Schemathesis failed: {result}")', source)


if __name__ == "__main__":
    unittest.main()
