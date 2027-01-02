"""REUSE-13F: exercise isolated shell control flow without real paid fixtures.

These stub commands never call Cargo, Node, PostgreSQL, MinIO, or the real
evidence writer. All mock output is confined to a temporary directory.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from ci_workflow_sources import PAID_E2E_SCRIPTS, expand_paid_e2e

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github/workflows"
FIXTURE_ENV = {
    "GITHUB_ACTIONS": "true",
    "PGHOST": "127.0.0.1",
    "PGDATABASE": "postgres",
    "TEST_DATABASE_URL": "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
    "MIGRATOR_URL": "postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci",
    "TOR_TEST_S3_ENDPOINT": "http://127.0.0.1:9000",
    "TOR_PAID_E2E_LANE": "paid",
}
STUB = r'''#!/usr/bin/python3
import json
import os
from pathlib import Path
import sys
import time

name = Path(sys.argv[0]).name
args = sys.argv[1:]
label = name + " " + " ".join(args)
with Path(os.environ["TRACE"]).open("a") as out:
    out.write(json.dumps([name, args, os.environ.get("TOR_PAID_CHECKOUT_ENABLED"),
                          os.environ.get("TOR_LAYER_READER_ENABLED")]) + "\n")
if name in ("psql", "curl", "nohup"):
    sys.exit(99)  # Negative controls must never touch PostgreSQL or the network.
if os.environ["FAIL_MATCH"] and os.environ["FAIL_MATCH"] in label:
    sys.exit(17)
# Exercise the real, read-only timing policy, not a stub that accepts any log.
if name == "python3" and args[0] == "tools/paid_e2e_profile.py":
    sys.path.insert(0, str(Path.cwd() / "tools"))
    from paid_e2e_profile import resolve_profile, verify_paid_log
    profile = resolve_profile(os.environ)
    if args[1:] == ["resolve"]:
        print(profile)
    elif len(args) == 3 and args[1] == "verify-log":
        try:
            with Path(args[2]).open() as log:
                verify_paid_log(profile, log)
        except ValueError as exc:
            print(exc, file=sys.stderr)
            sys.exit(1)
    else:
        sys.exit(99)
if name == "cargo" and "paid_grants_s3_pg" in args:
    Path(os.environ["TOR_PAID_GRANT_FIXTURE_PATH"]).write_text("test fixture")
    # Simulated shell-control-flow output only; never actual browser proof.
    assert "--show-output" in args
    for marker in ("DROP_U_CHROMIUM_CURRENT_GUEST_AND_CONFIRMED_PIN_OK",
                   "DROP_U_CHROMIUM_SAVED_AFTER_PAID_OK",
                   "DROP_U_SERVER_VERIFIED_SOURCE_RESTRICTED_SESSION_NO_GUEST_FULL_TEXT_OK",
                   "DROP_U_RESTRICTED_EXISTING_SOURCE_HTTP_SAME_ORIGIN_OK",
                   "DROP_U_ENCRYPTED_SEO_EXACT_SSR_AND_LIVE_MAP_OK",
                   "DROP_U_ENCRYPTED_SEO_REFRESH_WITHOUT_VISITOR_OK",
                   "S060_ENCRYPTED_REBUILD_OK",
                   "DROP_U_ENCRYPTED_GUEST_PREFIX_LEASE_AND_BOUNDED_HTTP_OK",
                   "DROP_U_FREE_ASSET_EXACT_CURRENT_SAVED_CIPHERTEXT_OK",
                   "DROP_U_FREE_ASSET_VERIFIED_SERVER_SOURCE_OK",
                   "DROP_U_FREE_ASSET_SAME_ORIGIN_HTTP_OK",
                   "DROP_U_FREE_ASSET_CHROMIUM_OPEN_OK",
                   "DROP_U_FREE_ASSET_CHROMIUM_RESTRICTED_OK",
                   "DROP_U_FREE_ASSET_CHROMIUM_SAVED_OK",
                   "DROP_U_ENCRYPTED_PACK_CATALOG_OK",
                   "PACK_DIRECT_BROWSER_SYNTHETIC_OK",
                   "PACK_DIRECT_BROWSER_CATALOG_OK",
                   "DROP_U_ENCRYPTED_PACK_SELECTION_OK",
                   "DROP_U_ENCRYPTED_PACK_VERIFIED_SOURCE_OK",
                   "DROP_U_TARIFF_CANDIDATE_OK",
                   "DROP_U_TARIFF_RECEIPT_OK",
                   "DROP_U_MANUAL_TARIFF_CAS_OK",
                   "DROP_U_VERIFIED_TARIFF_COMMAND_OK",
                   "DROP_U_TARIFF_SINGLE_PACK_RACES_OK",
                   "DROP_U_TARIFF_ILLUSTRATED_DENIAL_OK",
                   "DROP_U_TARIFF_CHECKOUT_BOTH_ORDERS_OK",
                   "DROP_U_TARIFF_ILLUSTRATED_PREFLIGHT_OK",
                   "DROP_U_TARIFF_ILLUSTRATED_ATOMIC_OK",
                   "DROP_U_TARIFF_PURCHASED_SINGLE_PACK_OK",
                   "DROP_U_TARIFF_PURCHASED_ILLUSTRATED_OK",
                   "DROP_U_TARIFF_GUEST_PREFIX_SINGLE_PACK_OK",
                   "DROP_U_TARIFF_SEO_SELECTION_OK",
                   "DROP_U_TARIFF_SAVED_SINGLE_PACK_OK",
                   "DROP_U_TARIFF_SAVED_ILLUSTRATED_BROWSER_OK",
                   "DROP_U_TARIFF_PURCHASED_TEXT_BROWSER_OK",
                   "DROP_U_TARIFF_PURCHASED_IMAGE_BROWSER_OK",
                   "DROP_U_TARIFF_SUPERSEDED_PURCHASE_OK",
                   "DROP_U_TARIFF_FINANCIAL_REFUND_OK",
                   "DROP_U_TARIFF_REFUND_SINGLE_PACK_OK",
                   "DROP_U_TARIFF_LAYER_SINGLE_PACK_OK",
                   "DROP_U_TARIFF_SCHEDULED_ATOMIC_OK",
                   "DROP_U_TARIFF_SCHEDULED_PACK_OK",
                   "DROP_U_TARIFF_SCHEDULED_TWO_CHAPTER_PACK_OK",
                   "DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_OK",
                   "DROP_U_TARIFF_SCHEDULED_ORDER_RECOVERY_OK",
                   "DROP_U_TARIFF_SCHEDULED_MID_READ_FENCES_OK",
                   "DROP_U_TARIFF_SCHEDULED_AUTHOR_RACES_OK",
                   "DROP_U_TARIFF_SCHEDULED_SLOT_EDGES_OK",
                   "DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_PACK_OK",
                   "DROP_U_TARIFF_STRESS_SINGLE_OK",
                   "DROP_U_TARIFF_STRESS_PACK_OK",
                   "DROP_U_TARIFF_SCHEDULED_TICK_OK",
                   "DROP_U_TARIFF_SCHEDULED_CYCLE_OK",
                   "DROP_U_TARIFF_SCHEDULED_PROCESS_RESTART_OK",
                   "DROP_U_TARIFF_READY_BATCH_OK",
                   ("DROP_U_TARIFF_CONTROLLED_CRASH_RECOVERY_PROOF_OK"
                    if os.environ.get("TOR_CI_PAID_E2E_PROFILE") == "quick"
                    else "DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK"),
                   "DROP_U_RUNTIME_VERIFIED_READER_OK",
                   "DROP_U_PAID_ASSET_VERIFIED_HTTP_OK",
                   "DROP_U_PAID_ASSET_VERIFIED_CHROMIUM_OK",
                   "DROP_U_PAID_SELECTED_SOURCE_HTTP_OK",
                   "DROP_U_PAID_SELECTED_SOURCE_CHROMIUM_OK"):
        if os.environ.get("OMIT_EVIDENCE") != marker:
            print(marker)
if name == "cargo" and "paid_grants_s3_pg" in args:
    if (os.environ.get("GITHUB_HEAD_REF", "").startswith("f/seo-")
            or os.environ.get("TOR_CI_DROP_U_READER_LOAD") == "1"):
        if os.environ.get("OMIT_EVIDENCE") != "S060_CONCURRENT_READERS_OK":
            print("S060_CONCURRENT_READERS_OK")
    if os.environ.get("OMIT_EVIDENCE") != "CI_S034_PRIMARY_REFUND_DENIAL_OK":
        print("CI_S034_PRIMARY_REFUND_DENIAL_OK")
    for _ in range(4):
        if os.environ.get("OMIT_EVIDENCE") != "CI_S034_REVOKED_GRANT_WAIT":
            print("CI_S034_REVOKED_GRANT_WAIT retries=0 milliseconds=0")
    if os.environ.get("TOR_CI_PAID_E2E_PROFILE") == "quick":
        for viewport in ("desktop", "mobile"):
            marker = "CI_S034_ISOLATED_REVOKED_GRANT_OK viewport=" + viewport
            if os.environ.get("OMIT_EVIDENCE") != marker:
                print(marker)
if name == "cargo" and "paid_grants_s3_pg" in args and os.environ.get("TOR_CI_DROP_U_READER_LOAD") == "1":
    for marker in ("DROP_U_TARIFF_READER_BASELINE_OK",
                   "DROP_U_TARIFF_READER_MIXED_OK",
                   "DROP_U_TARIFF_READER_DRAIN_OK",
                   "DROP_U_SCHEDULE_JITTER_RUNTIME_OK",
                   "DROP_U_TARIFF_READER_RESOURCES_OK phase=baseline",
                   "DROP_U_TARIFF_READER_RESOURCES_OK phase=mixed"):
        if os.environ.get("OMIT_EVIDENCE") != marker:
            print(marker + " mock_only=1")
if name == "node" and args[0] in (
    "tools/layer_reader_minio_chromium_e2e.cjs",
    "tools/paid_grant_webcrypto_e2e.mjs",
    "tools/paid_reader_minio_chromium_e2e.cjs",
    "tools/paid_reader_private_media_browser.cjs",
):
    assert Path(os.environ["TOR_PAID_GRANT_FIXTURE_PATH"]).is_file()
if name == "node" and args == ["tools/paid_reader_minio_chromium_e2e.cjs"]:
    if os.environ.get("MISSING_READY"):
        sys.exit(0)
    Path(os.environ["TOR_PAID_BROWSER_READY_PATH"]).write_text("ui-complete\n")
    if os.environ.get("CHECK_OVERLAP"):
        deadline = time.monotonic() + 5
        while "paid_scheduled_author_pg" not in Path(os.environ["TRACE"]).read_text():
            assert time.monotonic() < deadline, "author tests must overlap the expiry wait"
            time.sleep(0.02)
        time.sleep(0.1)
        if os.environ.get("FAIL_AFTER_READY"):
            sys.exit(19)
        with Path(os.environ["TRACE"]).open("a") as out:
            out.write(json.dumps(["mock-expiry-proof", [], None, None]) + "\n")
# These are simulated results only, never actual provider/PG evidence.
if name == "cargo" and "repositories::admin_s3_profiles::selection::free_snapshot" in args:
    assert "pg,s3" in args
    for test_name in (
        "old_request_keeps_exact_credentials_after_new_snapshot_is_prepared",
        "refuses_non_private_bucket_and_initial_review_revision",
        "every_pack_capability_rejects_another_valid_bucket_before_io",
        "all_pack_capabilities_pin_the_same_snapshot_until_they_are_dropped",
        "slot_rejects_wrong_bucket_stale_and_nonmonotonic_identity",
        "slot_concurrent_writers_only_one_cas_wins",
        "slot_rotation_rollback_preserves_old_request_and_rejects_aba",
        "slot_poison_fails_closed_without_recovery_or_fallback",
    ):
        if os.environ.get("OMIT_EVIDENCE") != test_name:
            print("test repositories::admin_s3_profiles::selection::free_snapshot::"
                  + test_name + " ... ok")
if name == "cargo" and "free_author_s3_pg" in args:
    for marker in ("S3_ADMIN_FREE_SNAPSHOT_PG_OK", "S3_ADMIN_DURABLE_FREE_AUTHORIZATION_PG_OK",
                   "S3_ADMIN_STOPPED_FREE_RECONCILIATION_PG_OK",
                   "S3_ADMIN_STOPPED_FREE_PROCESS_RESTART_PG_OK"):
        if os.environ.get("OMIT_EVIDENCE") != marker:
            print(marker)
if name == "cargo" and "layer_free_private_s3_pg" in args:
    for marker in ("DROP_U_LAYER_ARCHIVE_SELECTED_SOURCE_OK", "DROP_U_LAYER_ARCHIVE_ASSET_HTTP_OK",
                   "DROP_U_LAYER_ARCHIVE_ASSET_CHROMIUM_OK",
                   "DROP_U_LAYER_ARCHIVE_ASSET_INFLIGHT_REVOKE_OK"):
        if os.environ.get("OMIT_EVIDENCE") != marker:
            print(marker)
if name == "cargo" and "free_inventory_operator_pg_minio" in args:
    print("MOCK operator output")
if name == "bash" and args == ["tools/drop_04d_worker_ci.sh"]:
    print("MOCK worker output")
if name == "python3" and args[:3] == [
    "tools/verify_ci_gate.py", "record-foundation", "paid-private-e2e"
]:
    assert Path(args[3]).read_text() == "MOCK operator output\nMOCK worker output\n"
    Path(os.environ["GITHUB_OUTPUT"]).write_text("MOCK_ONLY\n")
if name == "python3" and args[:2] == ["tools/verify_ci_gate.py", "record-paid-lane"]:
    assert args[2] == os.environ["TOR_PAID_E2E_LANE"]
    if args[2] == "paid":
        assert len(args) == 4
        assert Path(args[3]).parent == Path(os.environ["RUNNER_TEMP"])
        sys.path.insert(0, str(Path.cwd() / "tools"))
        from paid_e2e_profile import resolve_profile, verify_paid_log
        with Path(args[3]).open() as log:
            verify_paid_log(resolve_profile(os.environ), log)
    else:
        assert len(args) == 3
    if os.environ.get("CHECK_OVERLAP"):
        assert "mock-expiry-proof" in Path(os.environ["TRACE"]).read_text()
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as out:
        out.write("MOCK_LANE_" + args[2] + "\n")
'''


class SharedPaidE2EAcceptanceTests(unittest.TestCase):
    def test_callers_keep_real_evidence_outputs_and_original_steps(self):
        for filename in ("tor-integration.yml", "tor-paid-grant-e2e.yml"):
            with self.subTest(filename=filename):
                raw = (WORKFLOWS / filename).read_text()
                job = re.split(r"\n  [a-z][a-z0-9-]+:\n",
                               raw.split("\n  paid-private-e2e:\n", 1)[1],
                               maxsplit=1)[0]
                self.assertIn("foundation_evidence: ${{ steps.foundation.outputs.foundation_evidence }}", job)
                self.assertEqual(job.count("        id: foundation\n"), 1)
                self.assertNotIn("services:", job)
                self.assertIn("runs-on: ubuntu-26.04", job)
                self.assertIn("run: bash tools/ci_native_pg18.sh start", job)
                self.assertIn("run: bash tools/ci_native_pg18.sh stop", job)
                self.assertIn("    strategy:\n      fail-fast: false\n"
                              "      matrix:\n        lane: [paid, free, import]\n", job)
                self.assertIn("TOR_PAID_E2E_LANE: ${{ matrix.lane }}", job)
                self.assertIn("key: paid-e2e-no-debug-v1-ubuntu26-pg18-${{ matrix.lane }}", job)
                self.assertIn("CARGO_PROFILE_DEV_DEBUG: '0'", job)
                self.assertIn("CARGO_PROFILE_TEST_DEBUG: '0'", job)
                self.assertNotIn("CARGO_PROFILE_TEST_OPT_LEVEL", job)
                self.assertNotIn("CARGO_PROFILE_TEST_DEBUG_ASSERTIONS", job)
                for lane in ("paid", "free", "import"):
                    self.assertIn(f"{lane}_evidence: ", job)
                self.assertIn("format('tor-paid-e2e-{0}-visual', matrix.lane)", job)
                # Coverage is explicitly opted in; ordinary CI retains the
                # original hard limit, including on push and unrelated PRs.
                coverage_gate = (
                    "((github.event_name == 'workflow_dispatch' && inputs.collect_coverage) || "
                    "(github.event_name == 'pull_request' && "
                    "contains(format('-{0}-', github.head_ref), '-test-coverage-')))"
                )
                scale_gate = (
                    "(matrix.lane == 'paid' && ((github.event_name == 'pull_request' && "
                    "(contains(format('-{0}-', github.head_ref), '-drop-u-scale-reader-') || "
                    "startsWith(github.head_ref, 'test/drop-u-release-consolidated-'))) || "
                    "(github.event_name == 'workflow_dispatch' && inputs.drop_u_reader_load)))"
                )
                timeout = ("    timeout-minutes: ${{ (" + coverage_gate + " || "
                           + scale_gate + ") && 75 || 35 }}")
                self.assertIn("TOR_CI_DROP_U_READER_LOAD:", job)
                self.assertIn("TOR_CI_NATIVE_PG_ACCOUNTING:", job)
                self.assertNotIn("job.services.postgres.id", job)
                self.assertEqual(
                    re.findall(r"^    timeout-minutes:.*$", job, re.MULTILINE),
                    [timeout],
                )
                self.assertIn(
                    "      - name: Opt in to coverage before any Rust build\n"
                    "        if: ${{ " + coverage_gate + " }}\n",
                    job,
                )
                self.assertIn(
                    "      - uses: Swatinem/rust-cache@v2\n"
                    "        if: ${{ !" + coverage_gate + " }}\n",
                    job,
                )
                self.assertIn("persist-credentials: false", job)
                for path in PAID_E2E_SCRIPTS:
                    self.assertEqual(job.count(f"        run: bash {path}\n"), 1)
                self.assertLess(job.index(PAID_E2E_SCRIPTS[0]), job.index(PAID_E2E_SCRIPTS[1]))
                self.assertLess(job.index(PAID_E2E_SCRIPTS[1]),
                                job.index("Install real Chromium before issuing short-lived S3 URLs"))
                self.assertLess(job.index("Install real Chromium before issuing short-lived S3 URLs"),
                                job.index("        id: foundation"))
                self.assertLess(job.index("        id: foundation"), job.index(PAID_E2E_SCRIPTS[2]))
                self.assertLess(job.index(PAID_E2E_SCRIPTS[2]), job.index("Save masked real NEwBOO"))
                capture_guard = "        if: always() && env.TOR_VISUAL_REVIEW == '1'"
                if filename != "tor-integration.yml":
                    capture_guard += " && github.event_name == 'workflow_dispatch'"
                self.assertIn("      - name: Save masked real NEwBOO reader screenshots (1440/390, light/dark)\n"
                              + capture_guard + "\n"
                              "        uses: actions/upload-artifact@v4", job)
                self.assertIn("path: ${{ runner.temp }}/tor-paid-reader-visual/*.png", job)
                self.assertIn("        if: failure()\n        run: tail -n 80", job)
                self.assertNotIn("continue-on-error:", job)
                expanded = expand_paid_e2e(job)
                for marker in (
                    "REVOKE ALL ON DATABASE tor_ci FROM PUBLIC;",
                    'test "$actual" = "$expected"',
                    "MINIO_API_CORS_ALLOW_ORIGIN=http://127.0.0.1:3098",
                    "--address 127.0.0.1:9000 --console-address 127.0.0.1:9001",
                    "cargo test -p tor-web --features s3-paid --test paid_grants_s3_pg",
                    "cargo test -p tor-web --features s3-free,s3-paid --test layer_free_private_s3_pg",
                    'python3 tools/verify_ci_gate.py record-foundation paid-private-e2e "$foundation_log"',
                ):
                    self.assertIn(marker, expanded)
        for path in PAID_E2E_SCRIPTS:
            subprocess.run(["/bin/bash", "-n", str(ROOT / path)], check=True)

    def invoke(self, path, fail="", override=None):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            trace, output = root / "trace", root / "mock-output"
            for name in ("cargo", "node", "python3", "bash", "psql", "curl", "nohup"):
                stub = root / name
                stub.write_text(STUB)
                stub.chmod(0o700)
            env = dict(FIXTURE_ENV, PATH=tmp + ":/usr/bin:/bin", TRACE=str(trace),
                       RUNNER_TEMP=tmp, GITHUB_OUTPUT=str(output), FAIL_MATCH=fail)
            env.update(override or {})
            result = subprocess.run(
                ["/bin/bash", str(ROOT / path)], cwd=ROOT, env=env,
                capture_output=True, text=True, check=False, timeout=20,
            )
            calls = [json.loads(line) for line in trace.read_text().splitlines()] if trace.exists() else []
            receipt = output.read_text() if output.exists() else None
            leftovers = (list(root.glob("tor-fnd07.*"))
                         + list(root.glob("tor-s3-snapshot.*"))
                         + list(root.glob("paid-grant-e2e.json"))
                         + list(root.glob("tor-paid-browser.*")))
            return result, calls, receipt, leftovers

    def test_mock_paid_sequence_keeps_short_url_checks_and_cleanup(self):
        result, calls, receipt, leftovers = self.invoke(PAID_E2E_SCRIPTS[2])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(receipt, "MOCK_LANE_paid\n")
        self.assertEqual(leftovers, [])
        purchase = next(i for i, c in enumerate(calls) if "paid_grants_s3_pg" in c[1])
        self.assertEqual(calls[purchase][2:], ["1", "1"])
        proof = calls[purchase + 1]
        self.assertEqual(proof[:1], ["python3"])
        self.assertEqual(proof[1][:2], ["tools/paid_e2e_profile.py", "verify-log"])
        self.assertTrue(Path(proof[1][2]).name.startswith("tor-s3-snapshot."))
        self.assertEqual([c[:2] for c in calls[purchase + 2:purchase + 6]], [
            ["node", ["tools/layer_reader_minio_chromium_e2e.cjs"]],
            ["node", ["tools/paid_grant_webcrypto_e2e.mjs"]],
            ["node", ["tools/paid_reader_minio_chromium_e2e.cjs"]],
            ["node", ["tools/paid_reader_private_media_browser.cjs"]],
        ])

    def test_opt_in_reader_load_requires_each_real_marker(self):
        for marker in ("DROP_U_TARIFF_READER_BASELINE_OK",
                       "DROP_U_TARIFF_READER_MIXED_OK",
                       "DROP_U_TARIFF_READER_DRAIN_OK",
                       "DROP_U_SCHEDULE_JITTER_RUNTIME_OK",
                       "DROP_U_TARIFF_READER_RESOURCES_OK phase=baseline",
                       "DROP_U_TARIFF_READER_RESOURCES_OK phase=mixed"):
            with self.subTest(marker=marker):
                result, calls, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], override={
                        "GITHUB_HEAD_REF": "feat/tor-drop-u-scale-reader-ci",
                        "OMIT_EVIDENCE": marker,
                    })
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(marker, result.stderr)
                self.assertIsNone(receipt)
                self.assertEqual(leftovers, [])
        result, calls, receipt, leftovers = self.invoke(
            PAID_E2E_SCRIPTS[2], override={
                "GITHUB_HEAD_REF": "test/drop-u-release-consolidated-ci",
                "OMIT_EVIDENCE": "DROP_U_SCHEDULE_JITTER_RUNTIME_OK",
            })
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("DROP_U_SCHEDULE_JITTER_RUNTIME_OK", result.stderr)
        self.assertIsNone(receipt)
        self.assertEqual(leftovers, [])
        result, calls, receipt, leftovers = self.invoke(
            PAID_E2E_SCRIPTS[2], override={
                "GITHUB_HEAD_REF": "test/drop-u-release-consolidated-20261217",
            })
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(receipt, "MOCK_LANE_paid\n")
        self.assertEqual(leftovers, [])
        result, calls, receipt, leftovers = self.invoke(
            PAID_E2E_SCRIPTS[2], override={"TOR_CI_DROP_U_READER_LOAD": "1"})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(receipt, "MOCK_LANE_paid\n")
        self.assertEqual(leftovers, [])

    def test_seo_load_requires_both_reader_phases(self):
        marker = "S060_CONCURRENT_READERS_OK"
        for env in ({"GITHUB_HEAD_REF": "f/seo-load"}, {"TOR_CI_DROP_U_READER_LOAD": "1"}):
            with self.subTest(env=env):
                result, _, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], override={**env, "OMIT_EVIDENCE": marker})
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(marker, result.stderr)
                self.assertIsNone(receipt)
                self.assertEqual(leftovers, [])

    def test_expiry_wait_overlaps_author_tests_but_must_finish_before_receipt(self):
        result, calls, receipt, leftovers = self.invoke(
            PAID_E2E_SCRIPTS[2], override={"CHECK_OVERLAP": "1"})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(receipt, "MOCK_LANE_paid\n")
        self.assertEqual(leftovers, [])
        self.assertEqual(calls[-2][0], "mock-expiry-proof")
        self.assertEqual(calls[-1][1][:3], ["tools/verify_ci_gate.py", "record-paid-lane", "paid"])
        self.assertEqual(calls[-1][1][3], next(
            c[1][2] for c in calls if c[1][:2] == ["tools/paid_e2e_profile.py", "verify-log"]))

    def test_reader_failure_and_missing_phase_marker_never_pass(self):
        for override, status in (
            ({"CHECK_OVERLAP": "1", "FAIL_AFTER_READY": "1"}, 19),
            ({"MISSING_READY": "1"}, 1),
        ):
            with self.subTest(override=override):
                result, calls, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], override=override)
                self.assertEqual(result.returncode, status, result.stderr)
                self.assertIsNone(receipt)
                self.assertEqual(leftovers, [])
                self.assertFalse(any("record-paid-lane" in c[1] for c in calls))

    def test_author_failure_cancels_pending_expiry_proof(self):
        result, calls, receipt, leftovers = self.invoke(
            PAID_E2E_SCRIPTS[2], fail="paid_author_pg", override={"CHECK_OVERLAP": "1"})
        self.assertEqual(result.returncode, 17, result.stderr)
        self.assertIsNone(receipt)
        self.assertEqual(leftovers, [])
        self.assertFalse(any("record-paid-lane" in c[1] for c in calls))

    def test_exact_partition_keeps_every_original_suite_and_import_receipt(self):
        expected = {
            "paid": ["g09_operator_http_pg", "paid_grants_s3_pg",
                     "paid_author_pg", "paid_scheduled_author_pg"],
            "free": ["free_author_s3_pg", "layer_free_private_s3_pg",
                     "free_expected_inventory_pg", "free_inventory_cycles_pg",
                     "free_expected_inventory_s3"],
            "import": ["free_inventory_operator_pg_minio"],
        }
        for lane, targets in expected.items():
            with self.subTest(lane=lane):
                result, calls, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], override={"TOR_PAID_E2E_LANE": lane})
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(leftovers, [])
                self.assertEqual([c[1][c[1].index("--test") + 1] for c in calls
                                  if c[0] == "cargo" and "--test" in c[1]], targets)
                self.assertEqual(receipt, ("MOCK_ONLY\n" if lane == "import" else "")
                                 + "MOCK_LANE_" + lane + "\n")
                snapshot = [c for c in calls
                            if "repositories::admin_s3_profiles::selection::free_snapshot" in c[1]]
                self.assertEqual(len(snapshot), int(lane == "free"))
                if snapshot:
                    self.assertIn("pg,s3", snapshot[0][1])
                    self.assertIn("--lib", snapshot[0][1])
                browsers = [c[1][0] for c in calls if c[0] == "node" and c[1][0] != "--check"]
                self.assertEqual(browsers, [
                    "tools/drop_06b_pack_chromium.cjs", "tools/d05_layer_toc_chromium.cjs",
                    "tools/layer_reader_minio_chromium_e2e.cjs",
                    "tools/paid_grant_webcrypto_e2e.mjs",
                    "tools/paid_reader_minio_chromium_e2e.cjs",
                    "tools/paid_reader_private_media_browser.cjs",
                ] if lane == "paid" else [])
                self.assertEqual(calls[-1][0], "python3")
                self.assertEqual(calls[-1][1][:3], ["tools/verify_ci_gate.py", "record-paid-lane", lane])
                if lane == "paid":
                    self.assertEqual(len(calls[-1][1]), 4)
                    self.assertEqual(calls[-1][1][3], next(
                        c[1][2] for c in calls
                        if c[1][:2] == ["tools/paid_e2e_profile.py", "verify-log"]))
                else:
                    self.assertEqual(len(calls[-1][1]), 3)
                self.assertEqual(sum(c[:2] == ["bash", ["tools/drop_04d_worker_ci.sh"]]
                                     for c in calls), int(lane == "import"))
                if lane == "import":
                    self.assertEqual(calls[-3][:2], ["bash", ["tools/drop_04d_worker_ci.sh"]])
                    self.assertEqual(calls[-2][1][:3],
                                     ["tools/verify_ci_gate.py", "record-foundation", "paid-private-e2e"])

    def test_failures_in_cargo_browser_pipes_and_verifier_do_not_emit_receipt(self):
        for lane, fail in (
            ("paid", "tools/paid_e2e_profile.py resolve"),
            ("paid", "paid_grants_s3_pg"),
            ("paid", "tools/paid_e2e_profile.py verify-log"),
            ("paid", "node tools/paid_grant_webcrypto_e2e.mjs"),
            ("paid", "node tools/paid_reader_minio_chromium_e2e.cjs"),
            ("paid", "record-paid-lane paid"),
            ("free", "repositories::admin_s3_profiles::selection::free_snapshot"),
            ("free", "free_author_s3_pg"),
            ("free", "record-paid-lane free"),
            ("import", "free_inventory_operator_pg_minio"),
            ("import", "bash tools/drop_04d_worker_ci.sh"),
            ("import", "record-foundation paid-private-e2e"),
        ):
            with self.subTest(lane=lane, fail=fail):
                result, calls, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], fail=fail, override={"TOR_PAID_E2E_LANE": lane})
                self.assertEqual(result.returncode, 17, result.stderr)
                self.assertIsNone(receipt)
                self.assertEqual(leftovers, [])
                self.assertIn(fail, calls[-1][0] + " " + " ".join(calls[-1][1]))

    def test_missing_drop_u_browser_evidence_stops_even_successful_cargo(self):
        for missing in (
            "DROP_U_CHROMIUM_CURRENT_GUEST_AND_CONFIRMED_PIN_OK",
            "DROP_U_CHROMIUM_SAVED_AFTER_PAID_OK",
            "DROP_U_SERVER_VERIFIED_SOURCE_RESTRICTED_SESSION_NO_GUEST_FULL_TEXT_OK",
            "DROP_U_RESTRICTED_EXISTING_SOURCE_HTTP_SAME_ORIGIN_OK",
            "DROP_U_ENCRYPTED_SEO_EXACT_SSR_AND_LIVE_MAP_OK",
            "DROP_U_ENCRYPTED_SEO_REFRESH_WITHOUT_VISITOR_OK",
            "S060_ENCRYPTED_REBUILD_OK",
            "DROP_U_ENCRYPTED_GUEST_PREFIX_LEASE_AND_BOUNDED_HTTP_OK",
            "DROP_U_FREE_ASSET_EXACT_CURRENT_SAVED_CIPHERTEXT_OK",
            "DROP_U_FREE_ASSET_VERIFIED_SERVER_SOURCE_OK",
            "DROP_U_FREE_ASSET_SAME_ORIGIN_HTTP_OK",
            "DROP_U_FREE_ASSET_CHROMIUM_OPEN_OK",
            "DROP_U_FREE_ASSET_CHROMIUM_RESTRICTED_OK",
            "DROP_U_FREE_ASSET_CHROMIUM_SAVED_OK",
            "DROP_U_ENCRYPTED_PACK_CATALOG_OK",
            "PACK_DIRECT_BROWSER_SYNTHETIC_OK",
            "PACK_DIRECT_BROWSER_CATALOG_OK",
            "DROP_U_ENCRYPTED_PACK_SELECTION_OK",
            "DROP_U_ENCRYPTED_PACK_VERIFIED_SOURCE_OK",
            "DROP_U_TARIFF_CANDIDATE_OK",
            "DROP_U_TARIFF_RECEIPT_OK",
            "DROP_U_MANUAL_TARIFF_CAS_OK",
            "DROP_U_VERIFIED_TARIFF_COMMAND_OK",
            "DROP_U_TARIFF_SINGLE_PACK_RACES_OK",
            "DROP_U_TARIFF_ILLUSTRATED_DENIAL_OK",
            "DROP_U_TARIFF_CHECKOUT_BOTH_ORDERS_OK",
            "DROP_U_TARIFF_ILLUSTRATED_PREFLIGHT_OK",
            "DROP_U_TARIFF_ILLUSTRATED_ATOMIC_OK",
            "DROP_U_TARIFF_PURCHASED_SINGLE_PACK_OK",
            "DROP_U_TARIFF_PURCHASED_ILLUSTRATED_OK",
            "DROP_U_TARIFF_GUEST_PREFIX_SINGLE_PACK_OK",
            "DROP_U_TARIFF_SEO_SELECTION_OK",
            "DROP_U_TARIFF_SAVED_SINGLE_PACK_OK",
            "DROP_U_TARIFF_SAVED_ILLUSTRATED_BROWSER_OK",
            "DROP_U_TARIFF_PURCHASED_TEXT_BROWSER_OK",
            "DROP_U_TARIFF_PURCHASED_IMAGE_BROWSER_OK",
            "DROP_U_TARIFF_SUPERSEDED_PURCHASE_OK",
            "DROP_U_TARIFF_FINANCIAL_REFUND_OK",
            "DROP_U_TARIFF_REFUND_SINGLE_PACK_OK",
            "DROP_U_TARIFF_LAYER_SINGLE_PACK_OK",
            "DROP_U_TARIFF_SCHEDULED_ATOMIC_OK",
            "DROP_U_TARIFF_SCHEDULED_PACK_OK",
            "DROP_U_TARIFF_SCHEDULED_TWO_CHAPTER_PACK_OK",
            "DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_OK",
            "DROP_U_TARIFF_SCHEDULED_ORDER_RECOVERY_OK",
            "DROP_U_TARIFF_SCHEDULED_MID_READ_FENCES_OK",
            "DROP_U_TARIFF_SCHEDULED_AUTHOR_RACES_OK",
            "DROP_U_TARIFF_SCHEDULED_SLOT_EDGES_OK",
            "DROP_U_TARIFF_SCHEDULED_ILLUSTRATED_PACK_OK",
            "DROP_U_TARIFF_STRESS_SINGLE_OK",
            "DROP_U_TARIFF_STRESS_PACK_OK",
            "DROP_U_TARIFF_SCHEDULED_TICK_OK",
            "DROP_U_TARIFF_SCHEDULED_CYCLE_OK",
            "DROP_U_TARIFF_SCHEDULED_PROCESS_RESTART_OK",
            "DROP_U_TARIFF_READY_BATCH_OK",
            "DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK",
            "DROP_U_RUNTIME_VERIFIED_READER_OK",
            "DROP_U_PAID_ASSET_VERIFIED_HTTP_OK",
            "DROP_U_PAID_ASSET_VERIFIED_CHROMIUM_OK",
            "DROP_U_PAID_SELECTED_SOURCE_HTTP_OK",
            "DROP_U_PAID_SELECTED_SOURCE_CHROMIUM_OK",
        ):
            with self.subTest(missing=missing):
                result, calls, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], override={"OMIT_EVIDENCE": missing})
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(missing, result.stderr)
                self.assertIsNone(receipt)
                self.assertEqual(leftovers, [])
                if missing == "DROP_U_TARIFF_NATURAL_CRASH_RECOVERY_PROOF_OK":
                    self.assertEqual(calls[-1][1][:2], ["tools/paid_e2e_profile.py", "verify-log"])
                else:
                    self.assertIn("paid_grants_s3_pg", calls[-1][1])
                self.assertFalse(any("record-paid-lane" in c[1] for c in calls))

    def test_quick_profile_requires_its_own_real_log_verifier(self):
        env = {
            "GITHUB_EVENT_NAME": "pull_request",
            "GITHUB_HEAD_REF": "test/paid-e2e-benchmark-fixture",
            "TOR_CI_PAID_E2E_PROFILE": "quick",
        }
        result, calls, receipt, leftovers = self.invoke(PAID_E2E_SCRIPTS[2], override=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("CI_PAID_E2E_PROFILE profile=quick lane=paid", result.stdout)
        self.assertEqual(receipt, "MOCK_LANE_paid\n")
        self.assertEqual(leftovers, [])
        for marker in (
            "DROP_U_TARIFF_CONTROLLED_CRASH_RECOVERY_PROOF_OK",
            "CI_S034_ISOLATED_REVOKED_GRANT_OK viewport=desktop",
            "CI_S034_ISOLATED_REVOKED_GRANT_OK viewport=mobile",
            "CI_S034_REVOKED_GRANT_WAIT",
            "CI_S034_PRIMARY_REFUND_DENIAL_OK",
        ):
            with self.subTest(marker=marker):
                result, calls, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], override={**env, "OMIT_EVIDENCE": marker})
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertEqual(calls[-1][1][:2], ["tools/paid_e2e_profile.py", "verify-log"])
                self.assertIsNone(receipt)
                self.assertEqual(leftovers, [])

    def test_missing_snapshot_evidence_stops_even_successful_cargo(self):
        for missing in (
            "old_request_keeps_exact_credentials_after_new_snapshot_is_prepared",
            "refuses_non_private_bucket_and_initial_review_revision",
            "every_pack_capability_rejects_another_valid_bucket_before_io",
            "all_pack_capabilities_pin_the_same_snapshot_until_they_are_dropped",
            "slot_rejects_wrong_bucket_stale_and_nonmonotonic_identity",
            "slot_concurrent_writers_only_one_cas_wins",
            "slot_rotation_rollback_preserves_old_request_and_rejects_aba",
            "slot_poison_fails_closed_without_recovery_or_fallback",
            "S3_ADMIN_FREE_SNAPSHOT_PG_OK",
            "S3_ADMIN_DURABLE_FREE_AUTHORIZATION_PG_OK",
            "S3_ADMIN_STOPPED_FREE_RECONCILIATION_PG_OK",
            "S3_ADMIN_STOPPED_FREE_PROCESS_RESTART_PG_OK",
        ):
            with self.subTest(missing=missing):
                result, calls, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], override={"OMIT_EVIDENCE": missing,
                                                "TOR_PAID_E2E_LANE": "free"})
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(missing, result.stderr)
                self.assertIsNone(receipt)
                self.assertEqual(leftovers, [])
                expected = ("free_author_s3_pg" if missing.startswith("S3_ADMIN_")
                            else "repositories::admin_s3_profiles::selection::free_snapshot")
                self.assertIn(expected, calls[-1][1])
                self.assertFalse(any("record-paid-lane" in c[1] for c in calls))

    def test_missing_layer_selected_source_proof_stops_free_lane(self):
        for marker in ("DROP_U_LAYER_ARCHIVE_SELECTED_SOURCE_OK",
                       "DROP_U_LAYER_ARCHIVE_ASSET_HTTP_OK",
                       "DROP_U_LAYER_ARCHIVE_ASSET_CHROMIUM_OK",
                       "DROP_U_LAYER_ARCHIVE_ASSET_INFLIGHT_REVOKE_OK"):
            with self.subTest(missing=marker):
                result, calls, receipt, leftovers = self.invoke(
                    PAID_E2E_SCRIPTS[2], override={"OMIT_EVIDENCE": marker,
                                                "TOR_PAID_E2E_LANE": "free"})
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn(marker, result.stderr)
                self.assertIsNone(receipt)
                self.assertEqual(leftovers, [])
                self.assertIn("layer_free_private_s3_pg", calls[-1][1])

    def test_unknown_lane_refused_before_any_test(self):
        for lane in ("", "all", "unknown"):
            result, calls, receipt, leftovers = self.invoke(
                PAID_E2E_SCRIPTS[2], override={"TOR_PAID_E2E_LANE": lane})
            self.assertEqual(result.returncode, 2)
            self.assertEqual(calls, [])
            self.assertIsNone(receipt)
            self.assertEqual(leftovers, [])

    def test_all_scripts_refuse_nonisolated_env_before_any_command(self):
        for path in PAID_E2E_SCRIPTS:
            for override in ({"GITHUB_ACTIONS": "false"}, {"PGHOST": "external.invalid"},
                             {"TEST_DATABASE_URL": "postgresql://external.invalid/production"}):
                with self.subTest(path=path, override=override):
                    result, calls, receipt, leftovers = self.invoke(path, override=override)
                    self.assertEqual(result.returncode, 2)
                    self.assertEqual(calls, [])
                    self.assertIsNone(receipt)
                    self.assertEqual(leftovers, [])
        result, calls, receipt, leftovers = self.invoke(
            PAID_E2E_SCRIPTS[2], override={"TOR_TEST_S3_ENDPOINT": "https://external.invalid"})
        self.assertEqual(result.returncode, 2)
        self.assertEqual(calls, [])
        self.assertIsNone(receipt)
        self.assertEqual(leftovers, [])


if __name__ == "__main__":
    unittest.main()
