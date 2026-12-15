"""FUZZ-05: passports must match the actual isolated fuzz workspace."""
import importlib.util
import json
from pathlib import Path
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]
FUZZ = ROOT / "fuzz"
MANIFEST = FUZZ / "manifests/targets-v1.json"


class FuzzTargetPassportTests(unittest.TestCase):
    def setUp(self):
        self.data = json.loads(MANIFEST.read_text(encoding="utf-8"))
        self.rows = self.data["targets"]

    def test_exact_target_inventory_and_status(self):
        self.assertEqual(self.data["schema"], "tor_fuzz_target_passports_v1")
        self.assertRegex(self.data["reviewed_against"], r"^[0-9a-f]{40}$")
        manifest = tomllib.loads((FUZZ / "Cargo.toml").read_text())
        actual = {item["name"]: item["path"] for item in manifest["bin"]}
        self.assertEqual(len(self.rows), len(actual))
        self.assertEqual({row["id"] for row in self.rows}, set(actual))
        for row in self.rows:
            with self.subTest(target=row["id"]):
                self.assertEqual(row["harness"], "fuzz/" + actual[row["id"]])
                version = (3 if row["id"] == "import_text" else
                           2 if row["id"] in {"crypto_envelope", "encrypted_pack", "import_zip", "import_docx",
                                                  "reader_manifest", "reader_preview", "account_validation"} else 1)
                self.assertEqual(row["corpus_schema"], f"{row['id']}-bytes-v{version}")
                self.assertEqual(row["state"], "implemented_smoke_only")
                self.assertEqual(row["coverage"]["status"], "not_measured")
                self.assertEqual(set(row["coverage"]["scope"]),
                                 {item["path"] for item in row["production"]})
                for field in ("owner", "origin", "limits", "generation", "oracles",
                              "controls", "gaps", "next", "isolation", "harness_evidence"):
                    self.assertTrue(row[field], msg=field)
        self.assertFalse(self.data["baseline"]["source_coverage_measured"])

    def test_engine_and_actual_smoke_profile(self):
        engine, profile = self.data["engine"], self.data["smoke"]
        manifest = tomllib.loads((FUZZ / "Cargo.toml").read_text())
        workflow = (ROOT / ".github/workflows/tor-rust-fuzz.yml").read_text()
        self.assertEqual(engine["name"], "libFuzzer")
        self.assertEqual(engine["driver"], "cargo-fuzz")
        self.assertEqual(manifest["dependencies"]["libfuzzer-sys"],
                         "=" + engine["libfuzzer_sys"])
        self.assertTrue((ROOT / engine["lock"]).is_file())
        for marker in (
            "FUZZ_TOOLCHAIN: " + engine["toolchain"],
            "CARGO_FUZZ_VERSION: '" + engine["cargo_fuzz_version"] + "'",
            "--sanitizer " + engine["sanitizer"],
            "-seed=" + str(profile["seed"]),
            "-runs=" + str(profile["runs"]),
            "-max_total_time=" + str(profile["max_total_time_seconds"]),
            "-timeout=" + str(profile["per_input_timeout_seconds"]),
            "-max_len=" + str(profile["max_input_bytes"]),
            "-rss_limit_mb=" + str(profile["rss_limit_mib"]),
            "timeout " + str(profile["outer_timeout_seconds"]) + "s",
            "retention-days: " + str(profile["artifact_retention_days"]),
        ):
            self.assertIn(marker, workflow)

    def test_seed_counts_and_size_match_generator(self):
        spec = importlib.util.spec_from_file_location("seed_corpus", FUZZ / "seed_corpus.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            module.seed(root)
            self.assertEqual({p.name for p in root.iterdir()},
                             {row["id"] for row in self.rows})
            for row in self.rows:
                files = list((root / row["id"]).iterdir())
                self.assertEqual(len(files), row["seed_count"], msg=row["id"])
                self.assertTrue(all(p.is_file() for p in files))
                self.assertTrue(all(0 < p.stat().st_size <= self.data["smoke"]["max_input_bytes"]
                                    for p in files))

    def test_source_and_harness_anchors(self):
        sources = {}
        count = 0
        for row in self.rows:
            evidence = [(item["path"], item["symbols"], True) for item in row["production"]]
            evidence += [(item["path"], item["anchors"], False)
                         for item in row["harness_evidence"]]
            for filename, anchors, production in evidence:
                relative = Path(filename)
                self.assertFalse(relative.is_absolute())
                self.assertNotIn("..", relative.parts)
                if (filename, production) not in sources:
                    source = (ROOT / relative).read_text(encoding="utf-8")
                    sources[filename, production] = (
                        source.split("#[cfg(test)]", 1)[0] if production else source
                    )
                self.assertTrue(anchors)
                for anchor in anchors:
                    with self.subTest(target=row["id"], source=filename, anchor=anchor):
                        self.assertIn(anchor, sources[filename, production])
                    count += 1
        print("FUZZ-05_PASSPORT_SUMMARY " + json.dumps({
            "targets": len(self.rows),
            "seeds": sum(row["seed_count"] for row in self.rows),
            "source_files": len({filename for filename, _ in sources}),
            "source_and_harness_anchors": count,
            "source_coverage_measured": 0,
        }, sort_keys=True))


if __name__ == "__main__":
    unittest.main()
