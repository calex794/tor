"""REUSE-13E-a: keep exact PG shard dispatch, timing and fail-fast behavior."""
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

from ci_workflow_sources import (
    PG_RUNTIME_CALL, PG_RUNTIME_PATH, PG_RUNTIME_PREFIX, PG_RUNTIME_REF,
    expand_pg_runtime,
)

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github/workflows"
FAKE_CARGO = """#!/bin/bash
printf '%s\\t%s\\t%s\\t%s\\t%s\\t%s\\t%s\\t%s\\n' "$*" "${TOR_PAID_CHECKOUT_ENABLED-unset}" "${TOR_DIRECT_SWAP_BROWSER_ENABLED-unset}" "${TOR_RIL_HMAC_KEY-unset}" "${TOR_ADMIN_SUPPORT_REFUNDS_ENABLED-unset}" "${TOR_REFUND_REJECTION_HTTP_ENABLED-unset}" "${TOR_MAIL_CAPTURE_REGISTRATION-unset}" "${TOR_MAIL_QUOTA_KEY-unset}" >> "$TRACE"
if [[ -n "$FAIL_MATCH" && "$*" == *"$FAIL_MATCH"* ]]; then
  exit 17
fi
"""

# The fixture harness must never execute a real psql client.
PANDA_SQL_FIXTURES = ("panda-delivery.sql", "panda-admin-test-delivery.sql",
                      "panda-identity.sql", "panda-admin-test-link.sql",
                      "panda-admin-test-consent.sql")
FAKE_PSQL = """#!/bin/bash
printf '%s\\n' "$*" >> "$SQL_TRACE"
if [[ -n "$FAIL_MATCH" && "$*" == *"$FAIL_MATCH"* ]]; then exit 17; fi
"""


class SharedPgRuntimeAcceptanceTests(unittest.TestCase):
    def test_real_callers_keep_shard_job_and_surrounding_steps(self):
        for filename in ("tor-integration.yml", "tor-pg-runtime.yml"):
            with self.subTest(filename=filename):
                text = (WORKFLOWS / filename).read_text()
                self.assertEqual(text.count(PG_RUNTIME_CALL), 1)
                job = re.split(r"\n  [a-z][a-z0-9-]+:\n",
                               text.split("\n  postgres-runtime:\n", 1)[1],
                               maxsplit=1)[0]
                self.assertEqual(job.count(PG_RUNTIME_CALL), 1)
                self.assertIn("shard: [foundation, reading, commerce]", job)
                self.assertIn("CI_PG_SHARD: ${{ matrix.shard }}", job)
                self.assertNotIn("services:", job)
                self.assertIn("runs-on: ubuntu-26.04", job)
                self.assertIn("run: bash tools/ci_native_pg18.sh start", job)
                self.assertIn("fail-fast: false", job)
                self.assertLess(job.index("Advance explicit-ID fixture sequences as schema owner"),
                                job.index(PG_RUNTIME_CALL))
                self.assertLess(job.index(PG_RUNTIME_CALL),
                                job.index("Disk usage after database and HTTP integration"))
                self.assertLess(job.index(PG_RUNTIME_CALL),
                                job.index("D-04 real HTTP and PostgreSQL sessions"))
                self.assertNotIn("ci_pg_phase_done ", job)
                self.assertNotIn("continue-on-error:", job)
        subprocess.run(["/bin/bash", "-n", str(PG_RUNTIME_PATH)], check=True)

    def invoke(self, shard, fail=""):
        # No actual Cargo, PostgreSQL, browser, S3 or network calls.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stub = root / "cargo"
            stub.write_text(FAKE_CARGO)
            stub.chmod(0o700)
            trace = root / "trace"
            sql_trace = root / "sql-trace"
            pg_stub = root / "psql"
            pg_stub.write_text(FAKE_PSQL)
            pg_stub.chmod(0o700)
            result = subprocess.run(
                ["/bin/bash", str(PG_RUNTIME_PATH)], cwd=ROOT,
                env={"PATH": tmp + ":/usr/bin:/bin", "TRACE": str(trace),
                     "CI_PG_SHARD": shard, "FAIL_MATCH": fail,
                     "SQL_TRACE": str(sql_trace),
                     "TEST_DATABASE_URL": "postgresql://fixture@127.0.0.1:1/tor_ci",
                     "TOR_PAID_CHECKOUT_ENABLED": "sentinel",
                     "TOR_DIRECT_SWAP_BROWSER_ENABLED": "sentinel",
                     "TOR_ADMIN_SUPPORT_REFUNDS_ENABLED": "sentinel",
                     "TOR_REFUND_REJECTION_HTTP_ENABLED": "sentinel"},
                capture_output=True, text=True, check=False,
            )
            rows = [line.split("\t") for line in trace.read_text().splitlines()] if trace.exists() else []
            sql = sql_trace.read_text().splitlines() if sql_trace.exists() else []
            if result.returncode == 0:
                expected = [
                    "-X -v ON_ERROR_STOP=1 --dbname postgresql://fixture@127.0.0.1:1/tor_ci"
                    " -f tests/postgres/" + name
                    for name in (PANDA_SQL_FIXTURES if shard == "foundation" else ())
                ]
                self.assertEqual(sql, expected)
            return result, rows

    def test_panda_sql_failure_stops_foundation(self):
        for fixture in PANDA_SQL_FIXTURES:
            with self.subTest(fixture=fixture):
                result, rows = self.invoke("foundation", fixture)
                self.assertEqual(result.returncode, 17)
                self.assertIn("--test panda_inbox_http_pg ", rows[-1][0])
                self.assertNotIn("CI_PG_PHASE_SECONDS phase=traffic_storage_catalog", result.stdout)

    def test_scale_is_required_after_shared_foundation_runtime(self):
        scale = "paid_opening_settings::scale::enot_opening_scale_sweep_sparse_catalog_and_busy_frontier"
        for filename in ("tor-integration.yml", "tor-pg-runtime.yml"):
            with self.subTest(filename=filename):
                text = (WORKFLOWS / filename).read_text()
                job = re.split(r"\n  [a-z][a-z0-9-]+:\n",
                               text.split("\n  postgres-runtime:\n", 1)[1],
                               maxsplit=1)[0]
                step = "      - name: Final DROP-U planner scale comparison (disposable foundation only)\n"
                self.assertEqual(job.count(step), 1)
                self.assertLess(job.index("Line A credential and login audit PostgreSQL checks"),
                                job.index(step))
                self.assertLess(job.index(step),
                                job.index("Collect coverage after successful runtime acceptance"))
                body = job.split(step, 1)[1].split("      - name:", 1)[0]
                self.assertIn("if: ${{ matrix.shard == 'foundation' }}", body)
                self.assertIn("TOR_CI_DROP_U_SCALE_FINAL: '1'", body)
                self.assertIn("set -o pipefail", body)
                self.assertIn(scale + " -- --ignored --exact --test-threads=1 --nocapture", body)
                self.assertIn("grep -Eq '(^|[[:space:]])DROP_U_TARIFF_PLANNER_AB_OK catalog=100000 settings=1024 baseline_pages=33 ready_pages=5 baseline_us='", body)
                self.assertIn("grep -Eq '(^|[[:space:]])DROP_U_TARIFF_PLANNER_SCALE_OK catalog=100000 settings=1024 pages=33 sweep_ms='", body)
                self.assertNotIn("continue-on-error:", body)
        result, rows = self.invoke("foundation")
        self.assertEqual(result.returncode, 0, result.stderr)
        scheduled = [row[0] for row in rows if "--test scheduled_release_pg " in row[0]]
        self.assertEqual(scheduled, [
            "test -p tor-books --test scheduled_release_pg -- --ignored --test-threads=1"
            " --skip enot_opening_scale_sweep_sparse_catalog_and_busy_frontier"
            " --skip enot_opening_scale_million_catalog_and_dense_ready_frontier"
        ])

    def test_million_scale_is_opt_in_and_after_sparse_witness(self):
        scale = "paid_opening_settings::million::enot_opening_scale_million_catalog_and_dense_ready_frontier"
        for filename in ("tor-integration.yml", "tor-pg-runtime.yml"):
            with self.subTest(filename=filename):
                text = (WORKFLOWS / filename).read_text()
                job = re.split(r"\n  [a-z][a-z0-9-]+:\n",
                               text.split("\n  postgres-runtime:\n", 1)[1],
                               maxsplit=1)[0]
                step = "      - name: Opt-in DROP-U million-book planner acceptance (disposable foundation only)\n"
                self.assertEqual(job.count(step), 1)
                self.assertLess(job.index("Final DROP-U planner scale comparison"), job.index(step))
                self.assertLess(job.index(step),
                                job.index("Collect coverage after successful runtime acceptance"))
                body = job.split(step, 1)[1].split("      - name:", 1)[0]
                self.assertIn("matrix.shard == 'foundation'", body)
                self.assertIn("-drop-u-scale-million-", body)
                self.assertIn("inputs.drop_u_scale_million", body)
                self.assertIn("TOR_CI_DROP_U_SCALE_MILLION: '1'", body)
                self.assertIn("set -o pipefail", body)
                self.assertIn(scale + " -- --ignored --exact --test-threads=1 --nocapture", body)
                self.assertIn("DROP_U_TARIFF_MILLION_FRONTIER_OK catalog=1000000 settings=10240 active=256", body)
                self.assertIn("DROP_U_TARIFF_MILLION_AB_OK baseline_pages=321 ready_pages=41", body)
                self.assertIn("DROP_U_TARIFF_MILLION_RESOURCE_OK seed_ms=", body)
                self.assertNotIn("continue-on-error:", body)

    def test_all_three_shards_keep_counts_order_timing_and_feature_flags(self):
        cases = (
            ("foundation", 65, 65, "ril_rollups_pg", "paid_assets_pg",
             ("traffic_storage_catalog", "books_import_authoring")),
            ("reading", 57, 57, "postgres_reading", "book_comments_http_pg",
             ("reading_library", "referrals_recommendations_social")),
            ("commerce", 59, 54, "slices_pg d_02_", "ril_behavior_consent_pg",
             ("commerce_support", "http_security")),
        )
        for shard, count, timed, first, last, phases in cases:
            with self.subTest(shard=shard):
                result, rows = self.invoke(shard)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(len(rows), count)
                mail = [row for row in rows if row[0].startswith("test -p tor-mail ")]
                self.assertEqual(len(mail), int(shard == "commerce"))
                if mail:
                    self.assertEqual(mail[0][0], "test -p tor-mail --features test-mail-loopback --test slices_pg -- --ignored --test-threads=1")
                support = [row for row in rows if row[0].startswith("test -p tor-support ")]
                self.assertEqual(len(support), int(shard == "commerce"))
                if support:
                    self.assertEqual(support[0][0], "test -p tor-support --test slices_pg -- --ignored --test-threads=1")
                self.assertTrue(all(len(row) == 8 for row in rows))
                self.assertIn(first, rows[0][0])
                self.assertIn(last, rows[-1][0])
                self.assertEqual(tuple(re.findall(r"CI_PG_PHASE_SECONDS phase=(\w+)", result.stdout)), phases)
                timing = re.findall(r"CI_PG_CARGO_MS seq=(\d+) .* status=(\d+)", result.stdout)
                self.assertEqual(timing, [(str(n), "0") for n in range(1, timed + 1)])
                rank = "test -p tor-ads --lib home_rank_pg_ -- --ignored --test-threads=1"
                self.assertEqual(sum(row[0] == rank for row in rows), int(shard == "commerce"))
                if shard == "commerce":
                    position = next(i for i, row in enumerate(rows) if row[0] == rank)
                    self.assertIn("--test batch_checkout_pg d_s035_", rows[position - 1][0])
                    self.assertIn("--test s020_age_checkout_http_pg ", rows[position + 1][0])
                self.assertEqual(sum("--lib perf_01_optional_shelves_pg " in row[0] for row in rows),
                                 int(shard == "foundation"))
                release = "test -p tor-web --test homepage_release_r3_pg -- --ignored --test-threads=1"
                self.assertEqual(sum(row[0] == release for row in rows), int(shard == "foundation"))
                if shard == "foundation":
                    position = next(i for i, row in enumerate(rows) if row[0] == release)
                    self.assertIn("--test search_pg -- --ignored", rows[position - 1][0])
                    self.assertIn("--test f04_rising_pg", rows[position + 1][0])
                    self.assertEqual(
                        sum("--test admin_s3_step_up_pg " in row[0] for row in rows), 1
                    )
                    self.assertEqual(sum("--test panda_admin_link_pg " in row[0] for row in rows), 1)
                activation = "test -p tor-web --features test-mail-loopback --lib managed_mail_activation_http_pg -- --ignored --test-threads=1 --show-output"
                self.assertEqual(
                    [row[6:] for row in rows if row[0] == activation],
                    [["1", "4f" * 32]] if shard == "foundation" else [],
                )
                for row in rows:
                    if row[0] != activation:
                        self.assertEqual(row[6:], ["unset", "unset"])
                handoff = "test -p tor-web --lib mail_06_support_handoff_pg -- --ignored --test-threads=1"
                self.assertEqual(sum(row[0] == handoff for row in rows), int(shard == "commerce"))
                if shard == "commerce":
                    position = next(i for i, row in enumerate(rows) if row[0] == handoff)
                    self.assertIn("--test support_http_pg e_11_", rows[position - 1][0])
                    self.assertIn("--test postgres_http", rows[position + 1][0])
                    self.assertEqual(
                        sum(row[0] == "test -p tor-web --test auth_spray_http_pg -- --ignored --test-threads=1"
                            for row in rows), 1
                    )
                    disabled = next(row for row in rows if "d_06_swap_http_disabled_by_default" in row[0])
                    enabled = next(row for row in rows if "d_06_swap_http_preview_csrf_actor" in row[0])
                    self.assertEqual(disabled[1:3], ["unset", "unset"])
                    self.assertEqual(enabled[1:3], ["1", "1"])
                    refund_disabled = [row for row in rows if "s036_refunds_not_routed_to_buyer" in row[0]]
                    refund_decisions = [row for row in rows if "s036_admin_support_search_exact_purchase_prepare_approve_and_replay" in row[0]]
                    self.assertEqual(len(refund_disabled), 1)
                    self.assertEqual(refund_disabled[0][1], "unset")
                    self.assertEqual(refund_disabled[0][4:6], ["unset", "unset"])
                    self.assertEqual(len(refund_decisions), 2)
                    self.assertEqual([row[1] for row in refund_decisions], ["1", "1"])
                    self.assertEqual([row[4:6] for row in refund_decisions], [["1", "0"], ["1", "1"]])
                    self.assertEqual(rows[-1][3], "4f" * 32)

    def test_rebalanced_fixtures_run_exactly_once_and_after_reading(self):
        commands = (
            "test -p tor-web --test s020_age_editor_http_pg -- --ignored --test-threads=1",
            "test -p tor-web --test s020_age_editor_browser_pg -- --ignored --test-threads=1",
            "test -p tor-web --test book_stars_http_pg -- --ignored --test-threads=1",
            "test -p tor-web --test chapter_thanks_http_pg -- --ignored --test-threads=1",
            "test -p tor-web --test book_stats_http_pg -- --ignored --test-threads=1",
            "test -p tor-web --test book_likes_http_pg -- --ignored --test-threads=1",
            "test -p tor-web --test book_comments_http_pg e_02_ -- --ignored --test-threads=1",
        )
        for shard in ("foundation", "reading", "commerce"):
            with self.subTest(shard=shard):
                result, rows = self.invoke(shard)
                self.assertEqual(result.returncode, 0, result.stderr)
                actual = [row[0] for row in rows]
                for command in commands:
                    self.assertEqual(actual.count(command), int(shard == "reading"))
                if shard == "reading":
                    self.assertEqual(tuple(actual[-len(commands):]), commands)
                    self.assertIn("test -p tor-discussions --test text_issues_pg", actual[-len(commands) - 1])
        self.assertEqual(sum(len(self.invoke(shard)[1])
                             for shard in ("foundation", "reading", "commerce")), 181)

    def test_failed_command_stops_each_path_and_invalid_shard_runs_nothing(self):
        for shard, match in (("foundation", "ril_rollups_pg"),
                             ("reading", "postgres_reading"),
                             ("commerce", "slices_pg d_02_"),
                             ("commerce", "d_06_swap_http_disabled_by_default"),
                             ("commerce", "auth_spray_http_pg"),
                             ("reading", "s020_age_editor_browser_pg"),
                             ("reading", "book_comments_http_pg"),
                             ("commerce", "mail_06_support_handoff_pg")):
            with self.subTest(shard=shard, match=match):
                result, rows = self.invoke(shard, match)
                self.assertEqual(result.returncode, 17)
                self.assertIn(match, rows[-1][0])
                self.assertNotIn("CI_PG_PHASE_SECONDS phase=http_security", result.stdout)
                if match not in ("d_06_swap_http_disabled_by_default", "auth_spray_http_pg",
                                 "s020_age_editor_browser_pg", "book_comments_http_pg",
                                 "mail_06_support_handoff_pg"):
                    self.assertEqual(len(rows), 1)
                    self.assertIn("status=17", result.stdout)
                if match in ("auth_spray_http_pg", "s020_age_editor_browser_pg",
                             "book_comments_http_pg", "mail_06_support_handoff_pg"):
                    self.assertIn("status=17", result.stdout)
                    self.assertFalse(any("ril_behavior_consent_pg" in row[0] for row in rows))
                    if shard == "reading":
                        self.assertNotIn("CI_PG_PHASE_SECONDS phase=referrals_recommendations_social",
                                         result.stdout)
                    if match == "mail_06_support_handoff_pg":
                        self.assertNotIn("CI_PG_PHASE_SECONDS phase=commerce_support", result.stdout)
                        self.assertFalse(any("--test postgres_http " in row[0] for row in rows))
        for shard in ("", "all", "unknown"):
            result, rows = self.invoke(shard)
            self.assertEqual(result.returncode, 2)
            self.assertEqual(rows, [])
            self.assertIn("Unsupported PostgreSQL CI shard", result.stderr)

    def test_home_rank_failure_stops_commerce_before_checkout(self):
        result, rows = self.invoke("commerce", "home_rank_pg_")
        self.assertEqual(result.returncode, 17)
        self.assertEqual(len(rows), 3)
        self.assertEqual(rows[-1][0], "test -p tor-ads --lib home_rank_pg_ -- --ignored --test-threads=1")
        self.assertIn("status=17", result.stdout)
        self.assertNotIn("CI_PG_PHASE_SECONDS phase=commerce_support", result.stdout)

    def test_expansion_rejects_invalid_guard_and_ambiguous_call(self):
        script = PG_RUNTIME_PATH.read_text()
        self.assertTrue(script.startswith(PG_RUNTIME_PREFIX))
        self.assertIn('command cargo "$@" || status=$?', script)
        for changed in (script.replace("set -e\n", "set +e\n", 1),
                        script.replace("foundation|reading|commerce)", "all|foundation|reading|commerce)", 1)):
            with self.assertRaises(ValueError):
                expand_pg_runtime(PG_RUNTIME_CALL, changed)
        for invalid in (PG_RUNTIME_CALL + PG_RUNTIME_CALL, PG_RUNTIME_REF):
            with self.assertRaises(ValueError):
                expand_pg_runtime(invalid, script)


if __name__ == "__main__":
    unittest.main()
