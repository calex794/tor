"""DR-AUTO-03: synthetic catalog and approval checks; never touch live PG/S3."""
import contextlib
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("pitr", ROOT / "ops/backup/managed-pitr.py")
pitr = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pitr)
backup = pitr.backup
health = pitr.health
SID = "7412345678901234567"
NOW = 10 * pitr.WEEK
CONFIG = b"""[global]
repo1-type=s3
repo1-s3-bucket=independent
repo1-s3-endpoint=backup.example
repo1-s3-region=test
repo1-s3-uri-style=path
repo1-s3-key-type=shared
repo1-s3-key=fixture
repo1-s3-key-secret=synthetic-secret
repo1-path=/tor-postgres-18
repo1-cipher-type=aes-256-cbc
repo1-cipher-pass=synthetic-cipher-passphrase-0123456789
repo1-storage-verify-tls=y
expire-auto=n
process-max=1

[tor]
pg1-path=/var/lib/postgresql/18/main
pg1-port=5432
pg1-socket-path=/var/run/postgresql
"""


def receipt(kind, stop, label, db=1, error=False):
    return {"type": kind, "timestamp": {"stop": stop}, "label": label,
            "database": {"id": db, "repo-key": 1}, "error": error}


def catalog(*records):
    return [{"name": "tor", "status": {"code": 0},
             "db": [{"id": 1, "repo-key": 1, "version": "18", "system-id": int(SID)}],
             "backup": list(records)}]


class ManagedPitr(unittest.TestCase):
    def test_strict_external_config(self):
        self.assertEqual(pitr.parse_config(CONFIG)["repo1-type"], "s3")
        for raw in (
            CONFIG.replace(b"repo1-type=s3", b"repo1-type=posix"),
            CONFIG.replace(b"repo1-s3-bucket=independent", b"repo1-s3-bucket=tore"),
            CONFIG.replace(b"backup.example", b"tore.storage.yandexcloud.net"),
            CONFIG.replace(b"repo1-storage-verify-tls=y", b"repo1-storage-verify-tls=n"),
            CONFIG.replace(b"expire-auto=n", b"expire-auto=y"),
            CONFIG.replace(b"expire-auto=n\n", b""),
            CONFIG.replace(b"process-max=1", b"process-max=16"),
            CONFIG.replace(b"/var/lib/postgresql/18/main", b"/var/lib/postgresql/18/other"),
            CONFIG.replace(b"5432", b"15432"),
            CONFIG + b"pg1-host=remote\n",
            CONFIG.replace(b"[tor]", b"[global]\n[tor]"),
            CONFIG.replace(b"repo1-path=/tor-postgres-18", b"repo1-path=/../tor"),
        ):
            with self.subTest(raw=raw):
                with self.assertRaises(backup.Refused):
                    pitr.parse_config(raw)

    def test_approval_pins_repo_and_cluster(self):
        digest = hashlib.sha256(CONFIG).hexdigest()
        record = {"schema_version": 1, "config_sha256": digest, "system_id": SID}
        app = backup.ROOT / "tor-app.env"
        files = {pitr.APPROVAL: json.dumps(record).encode(),
                 pitr.CONFIG: CONFIG, app: b"TOR_FREE_S3_BUCKET=tore\n"}
        with patch.object(pitr.os.path, "lexists", side_effect=lambda path: path in files), \
             patch.object(pitr, "read_config", side_effect=lambda: files[pitr.CONFIG]), \
             patch.object(backup, "read_file", side_effect=lambda path, mode: files[path]):
            self.assertEqual(pitr.approved(), (digest, SID))
            files[app] = b"TOR_FREE_S3_BUCKET=independent\n"
            with self.assertRaisesRegex(backup.Refused, "live_bucket_refused"):
                pitr.approved()
            files[app] = b"TOR_FREE_S3_BUCKET=tore\n"
            files[pitr.CONFIG] = CONFIG.replace(b"backup.example", b"other.example")
            with self.assertRaisesRegex(backup.Refused, "approval_changed"):
                pitr.approved()

    def test_no_approval_no_repository_or_db_commands(self):
        with patch.object(pitr.os.path, "lexists", return_value=False), \
             patch.object(backup, "call") as command:
            with self.assertRaisesRegex(backup.Refused, "external_acceptance_required"):
                pitr.schedule()
            with self.assertRaisesRegex(backup.Refused, "external_acceptance_required"):
                pitr.check_health()
            command.assert_not_called()

    def test_legacy_timer_prevents_parallel_scheduler(self):
        with patch.object(pitr.os.path, "lexists", side_effect=lambda p: p == pitr.LEGACY_TIMERS[0]), \
             patch.object(backup, "call") as command:
            with self.assertRaisesRegex(backup.Refused, "legacy_pitr"):
                pitr.schedule()
            command.assert_not_called()

    def test_archive_settings_and_exact_running_cluster(self):
        ident = {"system_id": SID, "version_num": 180001, "in_recovery": False}
        pg = {"data_directory": "/var/lib/postgresql/18/main", "archive_mode": "on",
              "archive_command": "pgbackrest --stanza=tor archive-push %p",
              "wal_level": "replica", "archive_timeout_seconds": 900}
        with patch.object(pitr, "pg_json", side_effect=[ident, pg]):
            self.assertEqual(pitr.require_cluster(SID), pg)
        for change in ({"system_id": "111"}, {"version_num": 170005}, {"in_recovery": True}):
            with patch.object(pitr, "pg_json", return_value={**ident, **change}):
                with self.assertRaisesRegex(backup.Refused, "cluster_mismatch"):
                    pitr.require_cluster(SID)
        for change in ({"archive_mode": "off"}, {"archive_command": "/bin/true"},
                       {"archive_timeout_seconds": 1800}):
            with patch.object(pitr, "pg_json", side_effect=[ident, {**pg, **change}]):
                with self.assertRaisesRegex(backup.Refused, "wal_not_activated"):
                    pitr.require_cluster(SID)

    def test_catalog_only_counts_current_valid_receipts(self):
        good = receipt("full", NOW - pitr.DAY, "initial")
        other = receipt("diff", NOW - 1, "other-cluster", db=2)
        failed = receipt("diff", NOW - 1, "failed", error=True)
        result = pitr.current_catalog(catalog(good, other, failed), SID, NOW)
        self.assertEqual(result[0]["backup"], [good])
        self.assertEqual(pitr.backup_due(result, NOW), "diff")
        with self.assertRaisesRegex(backup.Refused, "repository_cluster_mismatch"):
            pitr.current_catalog(catalog(good), "123", NOW)
        with self.assertRaisesRegex(backup.Refused, "initial_full_required"):
            pitr.current_catalog(catalog(failed, other), SID, NOW)
        with self.assertRaisesRegex(backup.Refused, "invalid_pitr_backup_receipt"):
            pitr.current_catalog(catalog(receipt("full", NOW + 1000, "future")), SID, NOW)

    def test_weekly_full_daily_diff_no_duplicate(self):
        cases = (
            ([receipt("full", NOW - pitr.WEEK, "full"),
              receipt("diff", NOW - 60, "diff")], "full"),
            ([receipt("full", NOW - pitr.DAY, "full")], "diff"),
            ([receipt("full", NOW - pitr.DAY - 60, "full"),
              receipt("diff", NOW - 60, "diff")], None),
        )
        for records, expected in cases:
            self.assertEqual(pitr.backup_due(pitr.current_catalog(catalog(*records), SID, NOW), NOW),
                             expected)

    def test_schedule_requires_new_receipt_and_does_not_expire(self):
        old = receipt("full", NOW - pitr.DAY, "initial")
        new = receipt("diff", NOW, "new")
        with patch.object(pitr, "approved", return_value=("pin", SID)), \
             patch.object(pitr, "require_cluster"), \
             patch.object(pitr.time, "time", return_value=NOW), \
             patch.object(health, "collect_pending", return_value=([], 70)), \
             patch.object(pitr, "catalog", side_effect=[catalog(old), catalog(old, new)]), \
             patch.object(pitr, "pgbackrest") as command:
            pitr.schedule()
            command.assert_called_once_with("--type=diff", "--archive-check",
                                            "--no-expire-auto", "backup", timeout=5 * 3600)
        with patch.object(pitr, "approved", return_value=("pin", SID)), \
             patch.object(pitr, "require_cluster"), \
             patch.object(pitr.time, "time", return_value=NOW), \
             patch.object(health, "collect_pending", return_value=([], 70)), \
             patch.object(pitr, "catalog", return_value=catalog(old)), \
             patch.object(pitr, "pgbackrest"):
            with self.assertRaisesRegex(backup.Refused, "new_backup_not_confirmed"):
                pitr.schedule()

    def test_low_disk_and_wal_backlog_prevent_backup(self):
        for pending, disk in (([], 24), ([601], 80)):
            with patch.object(pitr, "approved", return_value=("pin", SID)), \
                 patch.object(pitr, "require_cluster"), \
                 patch.object(health, "collect_pending", return_value=(pending, disk)), \
                 patch.object(pitr, "catalog") as remote:
                with self.assertRaises(backup.Refused):
                    pitr.schedule()
                remote.assert_not_called()

    def test_failed_health_invalidates_last_success(self):
        with patch.object(pitr.os, "umask"), \
             patch.object(pitr.os, "geteuid", return_value=0), \
             patch.dict(pitr.os.environ, {}, clear=True), \
             patch.object(pitr.sys, "argv", ["managed-pitr.py", "health"]), \
             patch.object(pitr.time, "time", return_value=NOW), \
             patch.object(pitr, "check_health", side_effect=health.HealthError("low_wal_disk_space")), \
             patch.object(backup, "state_write") as write:
            with self.assertRaises(health.HealthError):
                pitr.main()
            write.assert_called_once_with({"status": "BLOCKED", "checked_at": NOW}, pitr.STATE_NAME)

    def test_status_is_local_and_never_claims_restore(self):
        with patch.object(pitr, "approved", return_value=("pin", SID)), \
             patch.object(pitr.time, "time", return_value=NOW), \
             patch.object(backup, "state_read", return_value={
                 "approval": "pin", "status": "OK", "checked_at": NOW - 61}), \
             patch.object(backup, "call") as command, \
             contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(pitr.local_status(), 0)
            self.assertIn("PITR_HEALTH=OK", out.getvalue())
            self.assertIn("remote_restore_not_proved", out.getvalue())
            command.assert_not_called()
        with patch.object(pitr, "approved", side_effect=backup.Refused("no approval")), \
             contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(pitr.local_status(), 1)
            self.assertIn("PITR_HEALTH=BLOCKED", out.getvalue())

    def test_units_do_not_start_or_restart_postgres_or_split_lock_path(self):
        for service in ("tor-managed-pitr.service", "tor-managed-pitr-health.service"):
            text = (ROOT / "ops/backup" / service).read_text()
            self.assertNotIn("Requires=postgresql", text)
            self.assertNotIn("systemctl restart", text)
            self.assertNotIn("PrivateTmp=true", text)
            self.assertIn("ReadWritePaths=/tmp", text)
        source = (ROOT / "ops/backup/managed-pitr.py").read_text()
        for forbidden in ("ALTER SYSTEM", "pg_ctlcluster", "stanza-create", "pg_switch_wal("):
            self.assertNotIn(forbidden, source)
        self.assertIn("--no-expire-auto", source)


if __name__ == "__main__":
    unittest.main()
