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
        self.assertEqual(len(data["boolean"]), 33)
        self.assertEqual(data["boolean"]["TOR_DIRECT_SINGLE_READER_ENABLED"]["disposition"], "retain")
        self.assertEqual(data["boolean"]["TOR_INDEXNOW_SEND_ENABLED"]["disposition"], "retain")
        self.assertEqual(data["boolean"]["TOR_INDEXNOW_ENABLED"]["disposition"], "retain")
        self.assertIn("TOR_AUTH_TRUST_NGINX_REAL_IP", data["boolean"])
        self.assertEqual(
            data["boolean"]["TOR_BOOK_METADATA_IMPORT_ENABLED"]["disposition"], "retain"
        )
        self.assertEqual(data["modes"]["TOR_ADMISSION_MODE"], ["off", "observe", "enforce"])
        self.assertEqual(
            {name for name, item in data["boolean"].items()
             if item["disposition"] == "legacy_alias"},
            {"TOR_PASSWORD_RESET_ENABLED", "TOR_PASSWORD_RESET_QUEUE_ENABLED",
             "TOR_PAID_AUTHOR_PUBLISH_ENABLED", "TOR_SEO_HTTP_READY",
             "TOR_CHAPTER_SEO_HTTP_READY", "TOR_CHAPTER_SEO_WORKER_ENABLED"},
        )

    def test_retired_collection_is_not_a_production_option(self):
        data = catalog(ROOT)
        retired = data["retired_runtime_switches"]
        reviewed = data["reviewed_outside_guard"]
        self.assertEqual(len(retired), 7)
        self.assertEqual(len(reviewed), 8)
        self.assertFalse(set(retired) & set(data["boolean"]))
        for name, item in retired.items():
            contract = (ROOT / item["contract"]).read_text(encoding="utf-8")
            witness = (ROOT / item["witness"]).read_text(encoding="utf-8")
            self.assertIn(name, contract)
            self.assertIn('.env("' + name + '", "1")', witness)
        self.assertIn("TOR_FLOW_OBSERVATIONS_ENABLED", reviewed)
        self.assertNotIn("TOR_FLOW_OBSERVATIONS_ENABLED", retired)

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
        self.assertEqual(data["canonical_booleans_excluding_legacy_aliases"], 27)
        self.assertFalse(set(data["retired_runtime_switches"])
                         & set(data["additional_rust_switch_shaped_names"]))
        self.assertIn("rust_source", data["references"]["TOR_MAIL_DISPATCH_WORKER_ENABLED"])
        print("TOR_RUNTIME_FLAG_INVENTORY_OK "
              f"guarded={data['guarded_booleans']} "
              f"canonical={data['canonical_booleans_excluding_legacy_aliases']} "
              f"all_tor_identifiers={data['distinct_tor_names']}")
        print("TOR_RUNTIME_FLAG_REVIEW_CANDIDATES="
              + ",".join(data["additional_rust_switch_shaped_names"]))


if __name__ == "__main__":
    unittest.main()
