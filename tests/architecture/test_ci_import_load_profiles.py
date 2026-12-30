"""Offline exercise of real import profile selection and worker command wiring."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
GATE = ROOT / "tools/verify_ci_gate.py"
WORKER = ROOT / "tools/drop_04d_worker_ci.sh"


class CIImportProfileTests(unittest.TestCase):
    def invoke_worker(self, event, fail_matrix=False, fail_matrix_migrate=False,
                      head_ref="", omit_proof=""):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            trace = root / "trace"
            for name in ("psql", "cargo"):
                stub = root / name
                stub.write_text(
                    '#!/bin/bash\n'
                    'printf "%s %s %s\\n" "${0##*/}" "${TOR_DROP_LOAD_CHAPTERS:-}" "$*" >> "$TRACE"\n'
                    'if [[ ${0##*/} == cargo && $1 == run && $3 == tor-migrations ]]; then\n'
                    '  printf "migrate %s\\n" "${DATABASE_URL##*/}" >> "$TRACE"\n'
                    '  if [[ ${FAIL_MATRIX_MIGRATE:-} == 1 ]] && grep -q "DROP DATABASE tor_test WITH (FORCE)" "$TRACE"; then exit 24; fi\n'
                    'fi\n'
                    'if [[ ${TOR_AUTH_READ_MATRIX_CI:-} == 1 && ${0##*/} == cargo ]]; then\n'
                    '  printf "matrix %s %s %s %s\\n" "${TEST_DATABASE_URL##*/}" "${TOR_SEO_MODE:-}" "${TOR_CHAPTER_SEO_HTTP_READY:-}" "${TOR_CHAPTER_SEO_RENDER_GENERATION:-}" >> "$TRACE"\n'
                    '  if [[ ${FAIL_MATRIX:-} == 1 ]]; then exit 23; fi\n'
                    '  if [[ ${OMIT_PROOF:-} != AUTH_READ_OWNER_PILOT_PASS ]]; then\n'
                    '    echo "AUTH_READ_OWNER_PILOT_PASS: owner CAS, scope, CSRF, audit, open restore"\n'
                    '  fi\n'
                    '  if [[ ${OMIT_PROOF:-} != AUTH_READ_DB_SCOPE_PASS ]]; then\n'
                    '    echo "AUTH_READ_DB_SCOPE_PASS: exact validated scope, direct SQL denial, closed restore"\n'
                    '  fi\n'
                    '  if [[ ${OMIT_PROOF:-} != AUTH_READ_GENERAL_SCOPE_PASS ]]; then\n'
                    '    echo "AUTH_READ_GENERAL_SCOPE_PASS: exact general scope, runtime admission, audited restore"\n'
                    '  fi\n'
                    '  if [[ ${OMIT_PROOF:-} != AUTH_READ_GENERAL_INDEPENDENT_SEO_PASS ]]; then\n'
                    '    echo "AUTH_READ_GENERAL_INDEPENDENT_SEO_PASS: real binary, owner CAS, guest denial, authenticated full source, missing prerequisite refusal"\n'
                    '  fi\n'
                    'fi\n'
                )
                stub.chmod(0o700)
            env = dict(os.environ, PATH=temp + ":/usr/bin:/bin",
                       GITHUB_ACTIONS="true", GITHUB_HEAD_REF=head_ref, PGHOST="127.0.0.1",
                       PGUSER="postgres", PGDATABASE="postgres",
                       TEST_DATABASE_URL="postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
                       MIGRATOR_URL="postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_ci",
                       TOR_TEST_S3_ENDPOINT="http://127.0.0.1:9000",
                       TOR_DROP_LOAD_CHAPTERS="1", TRACE=str(trace),
                       FAIL_MATRIX="1" if fail_matrix else "0",
                       FAIL_MATRIX_MIGRATE="1" if fail_matrix_migrate else "0",
                       OMIT_PROOF=omit_proof,
                       TOR_AUTH_READ_MATRIX_CI="0")
            if event is None:
                env.pop("GITHUB_EVENT_NAME", None)
            else:
                env["GITHUB_EVENT_NAME"] = event
            result = subprocess.run(["/bin/bash", str(WORKER)], cwd=ROOT, env=env,
                                    capture_output=True, text=True, timeout=15)
            return result, trace.read_text().splitlines() if trace.exists() else []

    def test_only_pr_uses_25k_and_full_events_keep_100k(self):
        for event, chapters in (("pull_request", 25000), ("push", 100000),
                                ("schedule", 100000), ("workflow_dispatch", 100000)):
            with self.subTest(event=event):
                result, calls = self.invoke_worker(event)
                self.assertEqual(result.returncode, 0, result.stderr)
                cargo = [line for line in calls if line.startswith("cargo ")]
                self.assertEqual(len(cargo), 7)
                self.assertIn("free_import_transport_pg", cargo[1])
                self.assertIn("--skip drop_04d_100k_bounded_worker_import", cargo[2])
                self.assertIn("drop_04e_worker_faults", cargo[3])
                self.assertTrue(cargo[4].startswith(f"cargo {chapters} "))
                self.assertIn("drop_04d_100k_bounded_worker_import", cargo[4])
                self.assertNotIn("--skip", cargo[4])
                self.assertIn("--skip auth_read_restricted_matrix", cargo[2])
                self.assertIn("run -p tor-migrations --bin tor-migrate", cargo[5])
                self.assertIn("seo_restricted_matrix::auth_read_restricted_matrix", cargo[6])
                self.assertIn("--exact --ignored", cargo[6])
                self.assertIn("matrix tor_auth_read_ci public 1 1", calls)
                self.assertEqual([line for line in calls if line.startswith("migrate ")],
                                 ["migrate tor_test", "migrate tor_test"])
                retires = [i for i, line in enumerate(calls)
                           if "DROP DATABASE tor_test WITH (FORCE)" in line]
                creates = [i for i, line in enumerate(calls)
                           if "CREATE DATABASE tor_test OWNER tor_migrator" in line]
                self.assertEqual(len(retires), 1)
                self.assertEqual(len(creates), 2)
                self.assertLess(calls.index(cargo[4]), retires[0])
                self.assertLess(retires[0], creates[1])
                rename = next(i for i, line in enumerate(calls)
                              if "ALTER DATABASE tor_test RENAME TO tor_auth_read_ci" in line)
                migrations = [i for i, line in enumerate(calls)
                              if line == "migrate tor_test"]
                self.assertLess(creates[1], migrations[1])
                self.assertLess(migrations[1], rename)
                fence = [line for line in calls
                         if "DROP CONSTRAINT books_guest_read_rollout_closed" in line]
                # The shell must not remove the fence. The guarded matrix
                # verifies the closed schema and performs the scoped transition.
                self.assertEqual(fence, [])
                self.assertLess(rename, calls.index(cargo[6]))
                self.assertIn("AUTH_READ_OWNER_PILOT_PASS:", result.stdout)
                self.assertIn("AUTH_READ_DB_SCOPE_PASS:", result.stdout)
                self.assertIn("AUTH_READ_GENERAL_SCOPE_PASS:", result.stdout)
                self.assertIn("AUTH_READ_GENERAL_INDEPENDENT_SEO_PASS:", result.stdout)
                self.assertIn("DROP DATABASE IF EXISTS tor_auth_read_ci WITH (FORCE)", calls[-1])

    def test_full_pr_branch_uses_100k_in_real_worker(self):
        result, calls = self.invoke_worker("pull_request", head_ref="fix/seo-100k-20261208")
        self.assertEqual(result.returncode, 0, result.stderr)
        loads = [line for line in calls
                 if line.startswith("cargo 100000 ")
                 and "drop_04d_100k_bounded_worker_import" in line]
        self.assertEqual(len(loads), 1)
        result, calls = self.invoke_worker("pull_request", head_ref="fix/seo-100kb")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(any(line.startswith("cargo 25000 ") for line in calls))

    def test_missing_matrix_proof_fails_even_when_matrix_exit_is_green(self):
        for marker in (
            "AUTH_READ_OWNER_PILOT_PASS",
            "AUTH_READ_DB_SCOPE_PASS",
            "AUTH_READ_GENERAL_SCOPE_PASS",
            "AUTH_READ_GENERAL_INDEPENDENT_SEO_PASS",
        ):
            with self.subTest(marker=marker):
                result, calls = self.invoke_worker("pull_request", omit_proof=marker)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Missing AUTH-READ matrix proof: " + marker, result.stderr)
                self.assertIn("DROP DATABASE IF EXISTS tor_auth_read_ci WITH (FORCE)", calls[-1])

    def test_matrix_failure_still_destroys_only_dedicated_database(self):
        result, calls = self.invoke_worker("pull_request", fail_matrix=True)
        self.assertEqual(result.returncode, 23, result.stderr)
        self.assertIn("matrix tor_auth_read_ci public 1 1", calls)
        self.assertIn("DROP DATABASE IF EXISTS tor_auth_read_ci WITH (FORCE)", calls[-1])
        self.assertFalse(any("DROP DATABASE IF EXISTS tor_ci " in line
                             or "DROP DATABASE IF EXISTS tor_test " in line
                             for line in calls))

    def test_matrix_migration_failure_cleans_fresh_approved_database_before_rename(self):
        result, calls = self.invoke_worker("pull_request", fail_matrix_migrate=True)
        self.assertEqual(result.returncode, 24, result.stderr)
        self.assertEqual([line for line in calls if line.startswith("migrate ")],
                         ["migrate tor_test", "migrate tor_test"])
        self.assertIn("DROP DATABASE IF EXISTS tor_test WITH (FORCE)", calls[-1])
        self.assertFalse(any("ALTER DATABASE tor_test RENAME" in line
                             or "DROP CONSTRAINT books_guest_read_rollout_closed" in line
                             or "DROP DATABASE IF EXISTS tor_auth_read_ci " in line
                             for line in calls))

    def test_missing_or_unknown_event_refused_before_any_pg_or_cargo(self):
        for event in (None, "", "pull_request_target", "merge_group"):
            with self.subTest(event=event):
                result, calls = self.invoke_worker(event)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(calls, [])

    def test_cli_has_no_external_load_override(self):
        for event, chapters in (("pull_request", "25000"), ("push", "100000")):
            result = subprocess.run([sys.executable, str(GATE), "import-load-chapters"],
                                    env=dict(os.environ, GITHUB_EVENT_NAME=event, GITHUB_HEAD_REF="",
                                             TOR_DROP_LOAD_CHAPTERS="1"),
                                    capture_output=True, text=True, check=True, timeout=15)
            self.assertEqual(result.stdout.strip(), chapters)
