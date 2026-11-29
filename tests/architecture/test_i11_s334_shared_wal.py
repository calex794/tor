"""RECOVERY-10e-c1: preserve exact S334 evidence through the shared WAL drill."""
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]


class SharedS334Wal(unittest.TestCase):
    def test_seed_and_ciphertext_recovery_precede_common_dump(self):
        path = ROOT / "tools/tor_dr_s3_backup_smoke.sh"
        subprocess.run(["bash", "-n", str(path)], check=True)
        shell = path.read_text()
        self.assertIn("s3_34_seed_paid_v1_and_publish_v2", shell)
        self.assertIn("export RUNNER_TEMP=\"$work\"", shell)
        self.assertIn('HOME="$work/s334-minio/home"', shell)
        self.assertIn('server "$work/s334-minio/data"', shell)
        self.assertIn('rm -rf -- "$work/pack-fixture" "$work/single-fixture" "$work/s334-minio"', shell)
        self.assertLess(shell.index("\ns334_seed_and_archive\n"),
                        shell.index('source_finance="$(finance_snapshot'))
        self.assertLess(shell.index('source_finance="$(finance_snapshot'),
                        shell.index("pg_dump --host="))
        for marker in ("openssl rand -out", "s334-content-kek-v2.bin",
                       "sha256_ciphertext", "If-None-Match: *",
                       "== 403", "== 404", 'rm -- "$work/s334-source.enc"',
                       's3 --noproxy \'*\' --output "$work/s334-$edition.enc"',
                       "I11_S334_SHARED_CIPHERTEXT_ARCHIVE_OK"):
            self.assertIn(marker, shell)
        self.assertNotRegex(shell, r'--upload-file[^\n]*(kek|state\.json)')
        self.assertIn("-f tools/i11_s334_paid_recovery_facts.sql", shell)

    def test_composite_witness_runs_in_all_four_physical_snapshots(self):
        shell = (ROOT / "tools/i11_pitr_container.sh").read_text()
        launcher = (ROOT / "tools/i11_pitr_drill.py").read_text()
        host = (ROOT / "tools/tor_dr_s3_backup_smoke.sh").read_text()
        self.assertEqual(shell.count("-f /opt/tor-i11-tools/i11_s334_paid_recovery_facts.sql"), 4)
        self.assertIn("'i11_s334_paid_recovery_facts.sql'", launcher)
        self.assertIn('"$restored_finance" == "$source_finance"', shell)
        self.assertIn('"$app_finance" == "$source_finance"', shell)
        self.assertIn('"$TOR_I11_FINANCE_SHA256"', shell)
        self.assertLess(host.index("python3 tools/i11_pitr_drill.py --fixture-dump"),
                        host.index("I11_S334_SHARED_WAL_SNAPSHOT_OK"))
        self.assertIn("'schema_version': 8", shell)


    def test_physical_paid_reuses_binary_webcrypto_and_checks_ledger_before_revocation(self):
        host = (ROOT / "tools/tor_dr_s3_backup_smoke.sh").read_text()
        paid_path = ROOT / "tools/i11_pitr_paid_http.sh"
        subprocess.run(["bash", "-n", str(paid_path)], check=True)
        paid = paid_path.read_text()
        shell = (ROOT / "tools/i11_pitr_container.sh").read_text()
        launcher = (ROOT / "tools/i11_pitr_drill.py").read_text()
        self.assertIn("--test s334_paid_restore_pg_s3", host)
        self.assertIn('strip --strip-debug -o "$work/paid-http-test"', host)
        self.assertIn("i11_pitr_paid_http.sh", shell)
        self.assertIn("paid_grant_webcrypto_e2e.mjs", launcher)
        self.assertLess(paid.index("s3_34_verify_physical_paid_v1_and_rejected_keys"),
                        paid.index("paid_grant_webcrypto_e2e.mjs"))
        self.assertLess(paid.index("paid_grant_webcrypto_e2e.mjs"),
                        paid.index('[[ "$digest" == "$TOR_I11_FINANCE_SHA256" ]]'))
        self.assertLess(paid.index('[[ "$digest" == "$TOR_I11_FINANCE_SHA256" ]]'),
                        paid.index("s3_34_verify_physical_paid_revocations_after_witness"))
        self.assertIn("S334 unexpected pre-refund revocation", paid)
        for field in ("physical_paid_http_v1_v2_verified",
                      "physical_paid_webcrypto_v1_v2_verified",
                      "physical_paid_finance_unchanged_before_revocation",
                      "physical_paid_revocations_verified"):
            self.assertIn("'" + field + "': True", shell)
            self.assertIn("'" + field + "'", launcher)


if __name__ == "__main__":
    unittest.main()
