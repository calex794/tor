"""Isolated release-profile acceptance must not deploy or leak symbol files."""
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]


class BinarySizeReleaseAcceptanceTests(unittest.TestCase):
    def test_isolated_workflow_and_lanes(self):
        workflow = (ROOT / ".github/workflows/tor-binary-size-release-acceptance.yml").read_text()
        for marker in (
            "lane: [paid, free, import, symbols]",
            "runs-on: ubuntu-24.04",
            "contents: read",
            "persist-credentials: false",
            "ref: ${{ github.event.pull_request.head.sha || github.sha }}",
            "ci_prepare_noble_pg18.sh",
            "ci_native_pg18.sh start",
            "ci_native_pg18.sh stop",
            "ci_paid_e2e_start_minio.sh",
            "if: matrix.lane != 'symbols'\n        run: bash tools/ci_prepare_chromium.sh install-and-probe",
            "127.0.0.1:9000",
            "/tor-size-release-evidence/",
        ):
            self.assertIn(marker, workflow)
        for marker in (
            "secrets.", "environment:", "pull_request_target:", "  push:",
            "ssh ", "scp ", "tor-one-click-release", "tor-size-release-private",
        ):
            self.assertNotIn(marker, workflow)

    def test_script_guard_and_actual_release_evidence(self):
        path = ROOT / "tools/binary_size_release_acceptance.sh"
        script = path.read_text()
        subprocess.run(["bash", "-n", str(path)], check=True)
        for marker in (
            "cargo test --release --locked",
            "s3-covers,s3-free,s3-paid,s3-chapter-import",
            "witness target/release/tor-web",
            "DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK",
            "FND00_FREE_CANDIDATE_RUNTIME_OK",
            "--features s3-covers,s3-free,s3-chapter-import",
            "drop_04d_real_worker_recovers_staged_pack_after_lease_expiry",
            "DROP04D_WORKER_RETRY_PASS",
            'TOR_PAID_READER_SHOTS="$work/paid-reader-shots"',
            "s349_author_form_bodyless_pg_direct_browser_and_tamper_denial",
            "paid_grant_webcrypto_e2e.mjs",
            "objcopy --only-keep-debug",
            "strip --strip-all",
            "objcopy --add-gnu-debuglink",
            "zlib.crc32",
            "TOR_RELEASE_DEBUGLINK_OK",
            "git diff --exit-code HEAD -- Cargo.lock Cargo.toml",
        ):
            self.assertIn(marker, script)
        run = subprocess.run(
            ["bash", str(path), "symbols"], cwd=ROOT,
            env={"PATH": "/usr/bin:/bin", "GITHUB_ACTIONS": "false"},
            capture_output=True, text=True,
        )
        self.assertEqual(run.returncode, 2)
        self.assertIn("requires isolated hosted CI", run.stderr)


if __name__ == "__main__":
    unittest.main()
