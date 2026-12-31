"""FUZZ-03A: enforce isolated manifest and bounded campaign wiring."""
import importlib.util
import json
from pathlib import Path
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]
FUZZ = ROOT / "fuzz"
TARGETS = {
    "delivery_contracts", "reader_manifest", "reader_preview", "encrypted_pack",
    "import_text", "import_zip", "import_docx", "crypto_envelope", "free_pack_proof",
    "direct_entitlement", "account_validation",
    "finance_commands", "finance_allocation", "media_decode",
    "reading_progress", "recommendation_feedback", "search_filters",
    "editorial_commands", "mail_feedback",
}


class RustFuzzWiringTests(unittest.TestCase):
    def test_workspace_is_separate_and_dependencies_are_offline_features(self):
        manifest = tomllib.loads((FUZZ / "Cargo.toml").read_text())
        self.assertEqual(manifest["workspace"]["members"], ["."])
        self.assertTrue(manifest["package"]["metadata"]["cargo-fuzz"])
        self.assertFalse(manifest["package"]["publish"])
        self.assertEqual(set(manifest["dependencies"]), {
            "libfuzzer-sys", "tor-contracts", "tor-storage", "tor-books",
            "tor-commerce", "tor-accounts", "tor-ingest", "image",
            "zip", "aes-gcm", "flate2", "serde_json",
            "tor-reading", "tor-recommendations", "tor-search", "tor-ads", "tor-mail",
        })
        self.assertEqual(manifest["dependencies"]["libfuzzer-sys"], "=0.4.13")
        for name in ("tor-contracts", "tor-storage", "tor-books", "tor-commerce", "tor-accounts", "tor-ingest",
                     "tor-reading", "tor-recommendations", "tor-search", "tor-ads", "tor-mail"):
            self.assertFalse(manifest["dependencies"][name]["default-features"])
            self.assertNotIn("features", manifest["dependencies"][name])
        self.assertEqual({entry["name"] for entry in manifest["bin"]}, TARGETS)
        for entry in manifest["bin"]:
            self.assertFalse(entry["test"] or entry["doc"] or entry["bench"])
            source = (FUZZ / entry["path"]).read_text()
            self.assertIn("#![no_main]", source)
            self.assertIn("fuzz_target!", source)
        root = tomllib.loads((ROOT / "Cargo.toml").read_text())
        self.assertNotIn("fuzz", root["workspace"]["members"])
        locked = tomllib.loads((FUZZ / "Cargo.lock").read_text())
        self.assertEqual(locked["version"], 4)
        packages = {(entry["name"], entry["version"]) for entry in locked["package"]}
        self.assertIn(("tor-fuzz", "0.1.0"), packages)
        self.assertIn(("libfuzzer-sys", "0.4.13"), packages)
        self.assertIn(("tor-books", "0.1.0"), packages)
        self.assertIn(("tor-commerce", "0.1.0"), packages)
        self.assertIn(("tor-accounts", "0.1.0"), packages)
        self.assertIn(("tor-ingest", "0.1.0"), packages)
        self.assertIn(("image", "0.25.10"), packages)
        for name in ("tor-reading", "tor-recommendations", "tor-search", "tor-ads", "tor-mail"):
            self.assertIn((name, "0.1.0"), packages)
        self.assertIn(("zip", "9.8.2"), packages)

    def test_deterministic_nonempty_seed_corpus(self):
        spec = importlib.util.spec_from_file_location("seed_corpus", FUZZ / "seed_corpus.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        with tempfile.TemporaryDirectory() as first, tempfile.TemporaryDirectory() as second:
            def files(directory):
                root = Path(directory)
                module.seed(root)
                self.assertEqual({p.name for p in root.iterdir()}, TARGETS)
                return {p.relative_to(root): p.read_bytes() for p in root.rglob("*") if p.is_file()}
            original = files(first)
            self.assertEqual(original, files(second))
            self.assertEqual(len(original), 168)
            self.assertTrue(all(0 < len(value) <= 16_384 for value in original.values()))

    def test_workflow_fails_closed_and_keeps_reproduction_evidence(self):
        workflow = (ROOT / ".github/workflows/tor-rust-fuzz.yml").read_text()
        for value in (
            "contents: read", "persist-credentials: false", "nightly-2026-12-01",
            "CARGO_FUZZ_VERSION: '0.13.2'", "--locked", "--sanitizer address",
            "CARGO_NET_OFFLINE: 'true'", "timeout-minutes: 20", "timeout 180s",
            "-seed=1414484550", "-runs=10000", "-max_total_time=30", "-timeout=5",
            "-max_len=16384", "-rss_limit_mb=1024", "set -euo pipefail",
            'exit "$status"', "fuzz/Cargo.lock", "fuzz/corpus/", "fuzz/artifacts/",
            "fuzz/logs/", "if: always()", "git diff --exit-code -- Cargo.toml Cargo.lock fuzz/Cargo.lock",
            "git ls-files --error-unmatch fuzz/Cargo.lock",
            "metadata --locked --manifest-path fuzz/Cargo.toml",
            "fetch --locked --manifest-path fuzz/Cargo.toml",
            'CARGO_NET_OFFLINE=true cargo +"$FUZZ_TOOLCHAIN" fuzz build',
        ):
            self.assertIn(value, workflow)
        scope = json.loads((FUZZ / "manifests/smoke-scope-v1.json").read_text())
        self.assertEqual(set(scope["roots"]), TARGETS)
        for marker in ("fuzz/tools/smoke_plan.py", "fuzz/smoke-plan.json",
                       "needs.fuzz.outputs.coverage != 'false'", "fetch-depth: 2",
                       "PR_BASE_SHA:", "PR_HEAD_SHA:", "test_fuzz_smoke_plan.py"):
            self.assertIn(marker, workflow)
        self.assertIn("crates/books/**", workflow)
        self.assertIn("crates/commerce/**", workflow)
        self.assertIn("crates/accounts/**", workflow)
        self.assertIn("crates/ingest/**", workflow)
        for crate in ("reading", "recommendations", "search", "ads", "mail"):
            self.assertIn(f"crates/{crate}/**", workflow)
        self.assertNotIn("cp Cargo.lock fuzz/Cargo.lock", workflow)
        self.assertNotIn("continue-on-error", workflow)
        self.assertNotIn("pull_request_target", workflow)
        self.assertNotIn("secrets.", workflow)


if __name__ == "__main__":
    unittest.main()
