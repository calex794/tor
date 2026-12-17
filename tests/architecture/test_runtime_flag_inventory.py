"""Freeze the production switch inventory, not the current VPS values."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from audit_runtime_flags import catalog, parse_matches, report


class RuntimeFlagInventoryTests(unittest.TestCase):
    def test_guard_boolean_names_have_explicit_dispositions(self):
        data = catalog(ROOT)
        self.assertEqual(len(data["boolean"]), 28)
        self.assertEqual(
            {name for name, item in data["boolean"].items()
             if item["disposition"] == "legacy_alias"},
            {"TOR_PASSWORD_RESET_ENABLED", "TOR_PASSWORD_RESET_QUEUE_ENABLED"},
        )

    def test_source_scan_keeps_context_and_deduplicates_names(self):
        result = parse_matches(
            "crates/web/src/main.rs:11:TOR_TEST_ENABLED\n"
            "crates/web/src/main.rs:11:TOR_TEST_ENABLED\n"
            "crates/web/tests/a.rs:5:TOR_TEST_ENABLED\n"
            "ops/example.sh:1:TOR_SECRET_NAME\n"
        )
        self.assertEqual(result["TOR_TEST_ENABLED"]["rust_source"],
                         ["crates/web/src/main.rs:11"])
        self.assertEqual(result["TOR_TEST_ENABLED"]["tests"],
                         ["crates/web/tests/a.rs:5"])
        self.assertEqual(result["TOR_SECRET_NAME"]["operations"],
                         ["ops/example.sh:1"])

    def test_real_repository_inventory_is_reviewable_in_ci(self):
        data = report(ROOT)
        self.assertEqual(data["canonical_booleans_excluding_legacy_aliases"], 26)
        self.assertIn("rust_source", data["references"]["TOR_MAIL_DISPATCH_WORKER_ENABLED"])
        print("TOR_RUNTIME_FLAG_INVENTORY_OK "
              f"guarded={data['guarded_booleans']} "
              f"canonical={data['canonical_booleans_excluding_legacy_aliases']} "
              f"all_tor_identifiers={data['distinct_tor_names']}")
        print("TOR_RUNTIME_FLAG_REVIEW_CANDIDATES="
              + ",".join(data["additional_rust_switch_shaped_names"]))


if __name__ == "__main__":
    unittest.main()
