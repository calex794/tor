"""Review actual startup launch sites and the exhaustive AVAIL renderer.

This lexical contract covers named launches in the reviewed startup roots.
It deliberately does not pretend to discover arbitrary asynchronous work.
"""
from collections import Counter
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "docs/contracts/background-launch-inventory.json"
RUNTIME = ROOT / "crates/web/src/runtime_diagnostics/worker_runtime.rs"
RENDERER = ROOT / "crates/web/src/operator_overview/workers.rs"
LAUNCH = re.compile(
    r"(?<![\w:])(?:[A-Za-z_]\w*::)+(?:start(?:_\w+)?|spawn(?:_\w+)?)\b"
    r"|\.(?:spawn(?:_\w+)?|start(?:_\w+)?)\b"
    r"|\bstart_password_reset_handoff\b(?=\s*\()"
    r"|\bManagedMail::from_env\b"
)


def observed(source):
    source = source.split("#[cfg(test)]", 1)[0]
    source = re.sub(r"(?m)^\s*//.*$", "", source)
    return Counter(LAUNCH.findall(source))


def differences(source, expected):
    actual = observed(source)
    return actual - expected, expected - actual


class BackgroundLaunchInventoryTests(unittest.TestCase):
    def test_reviewed_startup_launches_have_exact_inventory(self):
        manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
        self.assertEqual(manifest["schema"], 1)
        workers = set()
        total = 0
        for path, items in manifest["sources"].items():
            with self.subTest(path=path):
                expected = Counter()
                for name, item in items.items():
                    self.assertIs(type(item["count"]), int)
                    self.assertGreater(item["count"], 0)
                    self.assertIn(item["coverage"], {"avail", "separate", "wrapper", "gap"})
                    expected[name] = item["count"]
                    if item["coverage"] == "avail":
                        self.assertTrue(item["workers"])
                        workers.update(item["workers"])
                    else:
                        self.assertTrue(item["note"])
                actual = (ROOT / path).read_text(encoding="utf-8")
                missing, extra = differences(actual, expected)
                self.assertFalse(missing, f"unregistered launches: {missing}")
                self.assertFalse(extra, f"stale inventory: {extra}")
                total += sum(expected.values())
        source = RUNTIME.read_text(encoding="utf-8")
        enum = re.search(r"pub enum Worker\s*\{([^}]+)\}", source)
        registry = re.search(r"const ALL:\s*\[Self;\s*(\d+)\]\s*=\s*\[(.*?)\];", source, re.S)
        self.assertIsNotNone(enum)
        self.assertIsNotNone(registry)
        variants = [line.strip().rstrip(",") for line in enum.group(1).splitlines() if line.strip()]
        order = re.findall(r"Self::(\w+)", registry.group(2))
        self.assertEqual(variants, order, "observation indices must be dense and unique")
        self.assertEqual(int(registry.group(1)), len(order))
        self.assertEqual(workers, set(order), "AVAIL registry/launch coverage mismatch")
        render = RENDERER.read_text(encoding="utf-8")
        rendered = re.findall(r"Worker::(\w+)\s*=>\s*\(", render)
        self.assertCountEqual(rendered, order)
        print(f"TOR_BACKGROUND_INVENTORY_OK launch_sites={total} avail_workers={len(order)}")

    def test_remaining_cycles_have_actual_local_observation_sites(self):
        manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
        self.assertEqual(len(manifest["new_cycle_sources"]), 10)
        for worker, path in manifest["new_cycle_sources"].items():
            with self.subTest(worker=worker):
                source = (ROOT / path).read_text(encoding="utf-8")
                self.assertEqual(source.count(f"worker_runtime::started(Worker::{worker})"), 1)
                self.assertEqual(source.count(f"worker_runtime::cycle(Worker::{worker})"), 1)
        self.assertFalse(any(
            item["coverage"] == "gap"
            for items in manifest["sources"].values() for item in items.values()
        ))

    def test_launch_inventory_reports_missing_extra_and_duplicate_sites(self):
        expected = Counter({"worker::start": 1})
        self.assertEqual(differences("worker::start();", expected), (Counter(), Counter()))
        self.assertEqual(differences("worker::start(); new_worker::start();", expected)[0],
                         Counter({"new_worker::start": 1}))
        self.assertEqual(differences("worker::start(); worker::start();", expected)[0],
                         Counter({"worker::start": 1}))
        self.assertEqual(differences("// worker::start();\nother()", expected)[1], expected)


if __name__ == "__main__":
    unittest.main()
