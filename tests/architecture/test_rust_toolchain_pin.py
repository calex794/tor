"""Guard one compiler source of truth across integration and release CI."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from ci_install_rust import install, read_toolchain

WORKFLOWS = ROOT / ".github" / "workflows"
EXPECTED = {
    "chapter-import-s3", "image-pipeline", "perf-static-import-ab",
    "perf-static-pack-cpu", "rec-feedback-acceptance", "rust-demo",
    "storage-crypto", "storage-s3", "tor-cover-browser", "tor-cover-s3",
    "tor-deploy-vm", "tor-disaster-recovery", "tor-f02-load", "tor-f04-sandbox",
    "tor-fnd06-two-release", "tor-http-load", "tor-integration",
    "tor-one-click-release", "tor-paid-grant-e2e", "tor-pg-reading-analytics",
    "tor-pg-rec-browser", "tor-pg-runtime", "tor-reader-visual",
    "tor-s3-candidate-build", "tor-s334-restore", "tor-vps-staging", "visual-smoke",
}


class RustToolchainPinTests(unittest.TestCase):
    def test_exact_repository_pin_and_workflow_coverage(self):
        channel = read_toolchain(ROOT / "rust-toolchain.toml")
        self.assertRegex(channel, r"^1\.\d+\.\d+$")
        observed = set()
        for path in WORKFLOWS.glob("*.yml"):
            text = path.read_text(encoding="utf-8")
            self.assertNotIn("dtolnay/rust-toolchain@", text, path.name)
            if "ci_install_rust.py" in text:
                observed.add(path.stem)
            if "--allow-legacy-stable" in text:
                self.assertEqual(path.stem, "tor-one-click-release")
        self.assertEqual(observed, EXPECTED)
        release = (WORKFLOWS / "tor-one-click-release.yml").read_text()
        self.assertIn('python3 "$RUNNER_TEMP/tor-release-control/tools/ci_install_rust.py" --allow-legacy-stable', release)
        self.assertLess(release.index('--timeout-seconds 1200 --pinned-main'),
                        release.index("ci_install_rust.py"))

    def test_legacy_escape_is_explicit_and_limited(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "rust-toolchain.toml"
            for value in ("stable", "nightly", "1.100", "1.100.1\nbad"):
                # The invalid newline case is intentionally malformed TOML.
                path.write_text(f'[toolchain]\nchannel = "{value}"\n'
                                'components = ["rustfmt", "clippy"]\n')
                with self.assertRaises(ValueError):
                    read_toolchain(path)
                if value == "stable":
                    self.assertEqual(read_toolchain(path, allow_legacy_stable=True), value)
                else:
                    with self.assertRaises(ValueError):
                        read_toolchain(path, allow_legacy_stable=True)

    def test_install_checks_version_before_export(self):
        with tempfile.TemporaryDirectory() as temp:
            output = Path(temp) / "env"
            env = {"GITHUB_ENV": str(output), "CARGO_INCREMENTAL": "1"}
            fake = subprocess.CompletedProcess([], 0, stdout="release: 1.100.1\n")
            with patch("ci_install_rust.subprocess.run", side_effect=[None, fake]) as run:
                install("1.100.1", env)
            self.assertEqual(run.call_args_list[0].args[0][:4],
                             ["rustup", "toolchain", "install", "1.100.1"])
            self.assertIn("RUSTUP_TOOLCHAIN=1.100.1\n", output.read_text())
            self.assertNotIn("CARGO_INCREMENTAL=", output.read_text())
            output.unlink()
            with patch("ci_install_rust.subprocess.run", side_effect=[None, fake]):
                with self.assertRaises(RuntimeError):
                    install("1.99.0", env)
            self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
