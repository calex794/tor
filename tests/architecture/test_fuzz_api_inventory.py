"""The fuzz inventory must distinguish contracts, methods and route shapes."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from fuzz_api_inventory import compare, inventory, operation_key  # noqa: E402


class FuzzInventoryTests(unittest.TestCase):
    def test_parameter_names_do_not_change_operation_identity(self):
        self.assertEqual(
            operation_key("/api/v1/books/{id}", "GET"),
            operation_key("/api/v1/books/{book_id}", "get"),
        )
        self.assertNotEqual(
            operation_key("/api/v1/files/{id}", "GET"),
            operation_key("/api/v1/files/{*path}", "GET"),
        )

    def test_methods_and_unimplemented_contracts_are_distinct(self):
        actual = {
            ("/api/v1/books/{id}", "GET"),
            ("/api/v1/books/{id}", "DELETE"),
            ("/login", "POST"),
        }
        spec = {"paths": {
            "/api/v1/books/{book_id}": {"get": {}, "patch": {}, "parameters": []},
        }}
        report = compare(actual, spec)
        self.assertEqual(3, report["route_operations"])
        self.assertEqual(2, report["api_operations"])
        self.assertEqual(2, report["contract_operations"])
        self.assertEqual(["GET"], [x["method"] for x in report["matched"]])
        self.assertEqual(["DELETE"], [x["method"] for x in report["registered_only"]])
        self.assertEqual(["PATCH"], [x["method"] for x in report["contract_only"]])

    def test_normalization_collisions_are_rejected(self):
        actual = {("/api/v1/books/{id}", "GET"), ("/api/v1/books/{other}", "GET")}
        spec = {"paths": {"/api/v1/books/{id}": {"get": {}}}}
        with self.assertRaisesRegex(ValueError, "ambiguous normalized operation"):
            compare(actual, spec)

    def test_current_repository_is_fully_accounted_for(self):
        report = inventory(ROOT)
        self.assertGreater(report["api_operations"], 0)
        self.assertGreater(len(report["matched"]), 0)
        self.assertEqual(
            report["api_operations"],
            len(report["matched"]) + len(report["registered_only"]),
        )
        self.assertEqual(
            report["contract_operations"],
            len(report["matched"]) + len(report["contract_only"]),
        )


if __name__ == "__main__":
    unittest.main()
