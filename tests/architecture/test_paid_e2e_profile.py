"""Offline policy/attestation negative controls for accelerated PAID CI."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from paid_e2e_profile import BENCHMARK_FILES, choose_profile, resolve_profile, verify_paid_log

NATURAL = "DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK"
CONTROLLED = "DROP_U_TARIFF_CONTROLLED_CRASH_RECOVERY_PROOF_OK"
WAIT = "CI_S034_REVOKED_GRANT_WAIT retries=0 milliseconds=0"
MARKERS = ["CI_S034_ISOLATED_REVOKED_GRANT_OK viewport=" + v for v in ("desktop", "mobile")]


class PaidTimingTests(unittest.TestCase):
    def test_only_reviewed_pr_paths_may_use_quick(self):
        safe = ["crates/web/assets/tor-catalog-v5.css", "crates/web/src/header_nav.rs"]
        self.assertEqual(choose_profile("pull_request", "fix/catalog", safe), "quick")
        self.assertEqual(choose_profile("pull_request", "fix/catalog", []), "full")
        for path in ("crates/web/src/paid_grants_http.rs", "crates/books/src/domain/mod.rs",
                     "crates/accounts/src/lib.rs", "Cargo.lock", "migrations/123.sql",
                     "tools/s034_single_paid_browser.cjs", "../bad", "foo\\bar"):
            self.assertEqual(choose_profile("pull_request", "fix/catalog", safe + [path]), "full")
        for event in ("push", "workflow_dispatch", "schedule", "pull_request_full", ""):
            self.assertEqual(choose_profile(event, "fix/catalog", safe), "full")
        for ref in ("", "fix/catalog-100k", "test/test-coverage-01", "test/drop-u-scale-reader-01",
                    "test/drop-u-release-consolidated-01"):
            self.assertEqual(choose_profile("pull_request", ref, safe), "full")

    def test_dedicated_benchmark_cannot_include_product_code(self):
        ref = "test/paid-e2e-benchmark-20261220"
        self.assertEqual(choose_profile("pull_request", ref, BENCHMARK_FILES), "quick")
        self.assertEqual(choose_profile("pull_request", ref,
                         [*BENCHMARK_FILES, "crates/web/src/lib.rs"]), "full")

    def test_resolver_never_shortens_full_acceptance(self):
        env = {"GITHUB_EVENT_NAME": "pull_request", "GITHUB_HEAD_REF": "fix/catalog",
               "TOR_CI_PAID_E2E_PROFILE": "quick"}
        self.assertEqual(resolve_profile(env), "quick")
        self.assertEqual(resolve_profile({}), "full")
        self.assertEqual(resolve_profile({**env, "TOR_CI_DROP_U_READER_LOAD": "1"}), "full")
        for event in ("push", "workflow_dispatch", "schedule", "pull_request_full", ""):
            self.assertEqual(resolve_profile({**env, "GITHUB_EVENT_NAME": event}), "full")
        for ref in ("", "fix/catalog-100k", "test/test-coverage-01",
                    "test/drop-u-scale-reader-01", "test/drop-u-release-consolidated-01"):
            self.assertEqual(resolve_profile({**env, "GITHUB_HEAD_REF": ref}), "full")

    def test_proof_profiles_are_not_interchangeable(self):
        primary = "CI_S034_PRIMARY_REFUND_DENIAL_OK"
        quick = [CONTROLLED, *MARKERS, primary, *([WAIT] * 4)]
        full = [NATURAL, primary, *([WAIT] * 3),
                "CI_S034_REVOKED_GRANT_WAIT retries=29 milliseconds=58000"]
        verify_paid_log("quick", quick)
        verify_paid_log("full", full)
        for profile, lines in (("quick", full), ("full", quick),
                               ("quick", quick + [NATURAL]), ("full", full + [CONTROLLED]),
                               ("quick", quick[:-1]), ("quick", quick[:1] + quick[2:]),
                               ("quick", quick + [WAIT]),
                               ("quick", [line for line in quick if line != primary]),
                               ("full", [line for line in full if line != primary]),
                               ("quick", quick + [primary]),
                               ("quick", quick[:-1] + [full[-1]])):
            with self.subTest(profile=profile, lines=lines), self.assertRaises(ValueError):
                verify_paid_log(profile, lines)

    def test_both_workflow_wrappers_consume_the_same_profile(self):
        for file in ("tor-integration.yml", "tor-paid-grant-e2e.yml"):
            self.assertIn("needs.select.outputs.paid_profile",
                          (ROOT / ".github/workflows" / file).read_text())
        script = (ROOT / "tools/ci_paid_e2e_acceptance.sh").read_text()
        self.assertIn('paid_e2e_profile.py verify-log "$snapshot_log"', script)
        self.assertIn('record-paid-lane "$lane" "$snapshot_log"', script)
