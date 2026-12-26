"""Verify isolated BINARY-SIZE-01 comparison and evidence contracts."""
import importlib.util
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("binary_size_lab", ROOT / "tools/binary_size_lab.py")
lab = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(lab)


class BinarySizeLabTests(unittest.TestCase):
    def test_baseline_and_experiment_profiles_are_isolated(self):
        inherited = {"PATH": "/usr/bin", "CARGO_PROFILE_RELEASE_LTO": "fat",
                     "RUSTFLAGS": "-C target-cpu=native", "CARGO_TARGET_DIR": "/foreign",
                     "CARGO_PROFILE_RELEASE_PANIC": "abort",
                     "CARGO_PROFILE_RELEASE_STRIP": "symbols"}
        baseline = lab.build_env("baseline", inherited)
        self.assertNotIn("RUSTFLAGS", baseline)
        expected_reference = {
            "OPT_LEVEL": "3", "LTO": "false", "CODEGEN_UNITS": "16",
            "STRIP": "debuginfo", "PANIC": "unwind", "DEBUG": "0",
            "DEBUG_ASSERTIONS": "false", "OVERFLOW_CHECKS": "false",
            "INCREMENTAL": "false", "RPATH": "false", "SPLIT_DEBUGINFO": "off",
        }
        self.assertEqual(lab.REFERENCE, expected_reference)
        self.assertEqual(
            {k.removeprefix("CARGO_PROFILE_RELEASE_"): v for k, v in baseline.items()
             if k.startswith("CARGO_PROFILE_RELEASE_")}, expected_reference)
        self.assertEqual(baseline["CARGO_TARGET_DIR"], str(ROOT / "target"))
        thin = lab.build_env("thin-cgu1", inherited)
        self.assertEqual(thin["CARGO_PROFILE_RELEASE_LTO"], "thin")
        self.assertEqual(thin["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"], "1")
        self.assertEqual(thin["CARGO_PROFILE_RELEASE_STRIP"], "symbols")
        for name, changes in lab.PROFILES.items():
            env = lab.build_env(name, inherited)
            self.assertEqual(
                {k.removeprefix("CARGO_PROFILE_RELEASE_"): v for k, v in env.items()
                 if k.startswith("CARGO_PROFILE_RELEASE_")}, expected_reference | changes)
            self.assertEqual(env["CARGO_PROFILE_RELEASE_PANIC"], "unwind")
        for name, level in (("opt2", "2"), ("size-s", "s"), ("size-z", "z")):
            profile = lab.build_env(name, inherited)
            self.assertEqual(profile["CARGO_PROFILE_RELEASE_OPT_LEVEL"], level)
            self.assertEqual(profile["CARGO_PROFILE_RELEASE_LTO"], "thin")
            self.assertEqual(profile["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"], "1")
            self.assertEqual(profile["CARGO_PROFILE_RELEASE_STRIP"], "symbols")
        self.assertEqual(lab.CLIENTS * lab.REQUESTS, 24000)
        self.assertEqual(lab.CLIENTS * lab.WARMUP_REQUESTS, 1600)
        self.assertEqual(inherited["CARGO_PROFILE_RELEASE_LTO"], "fat")
        self.assertEqual(inherited["CARGO_PROFILE_RELEASE_STRIP"], "symbols")
        self.assertEqual(lab.FEATURES, "s3-covers,s3-free,s3-paid,s3-chapter-import")

    def test_reference_keeps_symbols_and_excludes_dependency_debug_sections(self):
        baseline = ("  [ 3] .text  PROGBITS  0000  0000  0100  00 AX\n"
                    "  [37] .symtab SYMTAB  0000  0000  0020  18\n")
        lab.check_reference_sections(baseline)
        for invalid in ("", baseline.splitlines()[0],
                        baseline + "  [40] .debug_info PROGBITS 0000 0010 0010 00\n",
                        baseline + "  [41] .zdebug_line PROGBITS 0000 0010 0010 00\n"):
            with self.subTest(invalid=invalid), self.assertRaises(RuntimeError):
                lab.check_reference_sections(invalid)

    def test_manifest_review_for_package_and_build_overrides(self):
        lab.validate_manifest({})
        lab.validate_manifest({"profile": {"release": {
            "lto": "thin", "codegen-units": 1, "strip": "symbols"}}})
        for key in ("package", "build-override"):
            with self.assertRaisesRegex(RuntimeError, "explicit lab review"):
                lab.validate_manifest({"profile": {"release": {key: {"opt-level": 2}}}})

    def test_quantiles_and_separate_binary_totals(self):
        self.assertEqual(lab.percentile(list(range(1, 101)), 95), 95)
        self.assertEqual(lab.percentile(list(range(1, 101)), 99), 99)
        with self.assertRaises(ValueError):
            lab.percentile([], 95)
        fixture = {"rps": 50, "p50_ms": 8, "p95_ms": 20, "p99_ms": 30,
                   "startup_ms": 100, "warm_rss_kib": 1024, "peak_rss_kib": 2048,
                   "server_cpu_seconds": 12, "requests": lab.CLIENTS * lab.REQUESTS,
                   "errors": 0, "cpu_seconds_per_1000_requests": 0.5,
                   "elapsed_seconds": 480}
        sizes = {profile: {name: {"bytes": count} for name in lab.BINARIES}
                 for profile, count in (("baseline", 1024), ("strip", 512), ("thin", 256))}
        samples = {profile: [dict(fixture) for _ in range(3)] for profile in sizes}
        result, markdown = lab.summarize("thin", sizes, {}, samples)
        self.assertEqual(result["baseline"]["release_bytes"], 3072)
        self.assertEqual(result["thin"]["release_bytes_delta_pct"], -75)
        self.assertEqual(result["strip"]["rps_delta_pct"], 0)
        self.assertEqual(result["thin"]["cpu_seconds_per_1000_requests"], 0.5)
        self.assertEqual(result["thin"]["cpu_seconds_per_1000_requests_delta_pct"], 0)
        self.assertEqual(result["thin"]["requests_total"], 72000)
        self.assertEqual(result["thin"]["replicate_ranges"]["rps"], {"min": 50, "max": 50})
        self.assertIn("CPU s/1k GET", markdown)
        self.assertIn("24000 GET requests", markdown)
        self.assertIn("advisory", markdown)
        samples["thin"][0]["requests"] = 1
        with self.assertRaises(RuntimeError):
            lab.summarize("thin", sizes, {}, samples)
        samples["thin"][0]["requests"] = lab.CLIENTS * lab.REQUESTS
        samples["thin"].pop()
        with self.assertRaises(RuntimeError):
            lab.summarize("thin", sizes, {}, samples)

    def test_runtime_env_does_not_inherit_external_credentials(self):
        with patch.dict(os.environ, {"AWS_ACCESS_KEY_ID": "not-a-fixture",
                                     "TOR_FREE_S3_BUCKET": "live",
                                     "DATABASE_URL": "not-a-fixture"}):
            env = lab.server_env(Path("/tmp/size-fixture"))
        self.assertEqual(env["DATABASE_URL"], lab.APP)
        self.assertEqual(env["TOR_LISTEN_ADDR"], "127.0.0.1:3089")
        self.assertNotIn("AWS_ACCESS_KEY_ID", env)
        self.assertNotIn("TOR_FREE_S3_BUCKET", env)
        self.assertEqual(env["AWS_EC2_METADATA_DISABLED"], "true")

    def test_refuses_non_runner_before_any_mutation(self):
        with patch.dict(os.environ, {"GITHUB_ACTIONS": "false"}), \
                patch("sys.argv", ["binary_size_lab.py", "--candidate", "thin"]):
            with self.assertRaisesRegex(RuntimeError, "disposable"):
                lab.main()

    def test_workflow_never_deploys_or_uploads_binaries(self):
        text = (ROOT / ".github/workflows/tor-binary-size.yml").read_text()
        for forbidden in ("secrets.", "environment:", "pull_request_target:", "  push:",
                          "ssh ", "scp ", "tor-one-click-release", "actions/cache",
                          "Swatinem/rust-cache"):
            self.assertNotIn(forbidden, text)
        self.assertIn("contents: read", text)
        self.assertIn("runs-on: ubuntu-24.04", text)
        self.assertIn("persist-credentials: false", text)
        self.assertIn("/tor-size-evidence/", text)
        self.assertNotIn("/tor-size-work", text)
        self.assertIn("ci_native_pg18.sh stop", text)


if __name__ == "__main__":
    unittest.main()
