"""DR-AUTO-01: default deployment, no real apt, S3, or PostgreSQL in tests."""
import hashlib
import importlib.util
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("backup", ROOT / "ops/backup/managed-backup.py")
backup = importlib.util.module_from_spec(spec)
spec.loader.exec_module(backup)

CONFIG = b"""RESTIC_REPOSITORY=s3:https://backup.example/independent/tor
RESTIC_PASSWORD_FILE=/etc/tor/offsite-restic-password
AWS_ACCESS_KEY_ID=fixture
AWS_SECRET_ACCESS_KEY=fixture
"""


class ManagedBackup(unittest.TestCase):
    def test_strict_config(self):
        self.assertEqual(backup.config_env(CONFIG)["RESTIC_REPOSITORY"],
                         "s3:https://backup.example/independent/tor")
        for raw in (CONFIG.replace(b"independent", b"tore"),
                    CONFIG.replace(b"backup.example", b"tore.example"),
                    CONFIG.replace(b"fixture", b"$(touch /tmp/test)"),
                    CONFIG + b"RESTIC_REPOSITORY=s3:https://second.example/a/b\n",
                    CONFIG + b"AWS_PROFILE=unsafe\n",
                    CONFIG.replace(b"https://", b"http://")):
            with self.subTest(raw=raw):
                with self.assertRaises((ValueError, UnicodeError)):
                    backup.config_env(raw)

    def test_missing_approval_cannot_contact_repository(self):
        with patch.object(backup.os.path, "lexists", return_value=False), \
             patch.object(backup, "call") as command:
            with self.assertRaisesRegex(backup.Refused, "external_repository_not_approved"):
                backup.backup()
            command.assert_not_called()

    def test_approval_pins_destination_and_password(self):
        secret = b"fixture-password\n"
        marker = (hashlib.sha256(CONFIG + b"\0" + secret).hexdigest() + "\n").encode()
        files = {backup.CONFIG: CONFIG, backup.PASSWORD: secret, backup.APPROVAL: marker}
        with patch.object(backup.os.path, "lexists", return_value=True), \
             patch.object(backup, "read_file", side_effect=lambda path, mode: files[path]):
            self.assertEqual(backup.approved_environment()[1], marker.decode().strip())
            files[backup.CONFIG] = CONFIG.replace(b"independent", b"other-bucket")
            with self.assertRaisesRegex(backup.Refused, "approval_changed"):
                backup.approved_environment()

    def test_config_archive_is_stable_and_excludes_recovery_password(self):
        paths = {Path(name): b"fixture\n" for name, _, required in backup.CONFIG_FILES if required}
        with patch.object(backup.os.path, "lexists", side_effect=lambda path: path in paths), \
             patch.object(backup, "read_file", side_effect=lambda path, mode: paths[path]):
            archive = backup.configuration_archive()
            self.assertEqual(archive, backup.configuration_archive())
            with tarfile.open(fileobj=io.BytesIO(archive)) as source:
                self.assertIn("etc/tor/tor-app.env", source.getnames())
                self.assertNotIn("etc/tor/offsite-restic-password", source.getnames())
                self.assertEqual(source.getmember("etc/tor/tor-app.env").mode, 0o600)
            paths[Path("/etc/tor/tor-runtime.env")] = b"fixture\n"
            with self.assertRaisesRegex(backup.Refused, "runtime_pair_missing"):
                backup.configuration_archive()

    def test_daily_schedule_and_clock_rollback(self):
        self.assertTrue(backup.due(100000, None))
        self.assertTrue(backup.due(100000, 100000 - backup.DAY))
        self.assertTrue(backup.due(100000, 100001))
        self.assertFalse(backup.due(100000, 99999))

    def test_package_preparation_only_installs_missing(self):
        with patch.object(backup.shutil, "which", side_effect=lambda name, **_: "/usr/bin/" + name), \
             patch.object(backup, "call") as command:
            backup.prepare_tools()
            command.assert_not_called()

    def test_backup_config_first_then_pg_and_no_duplicate_hourly_dump(self):
        calls = []
        states = []
        initial = {}
        # The real database, filesystem and object provider are never contacted.
        def invoke(args, **kw):
            calls.append(args)
            self.assertNotIn("fixture", args)
            return b""
        with patch.object(backup, "approved_environment",
                          return_value=({"AWS_SECRET_ACCESS_KEY": "fixture"}, "approved")), \
             patch.object(backup, "check_restic"), \
             patch.object(backup, "configuration_archive", return_value=b"synthetic config"), \
             patch.object(backup, "state_read", side_effect=lambda: dict(states[-1] if states else initial)), \
             patch.object(backup, "state_write", side_effect=lambda state: states.append(dict(state))), \
             patch.object(backup, "call", side_effect=invoke), \
             patch.object(backup.os, "open", return_value=1), \
             patch.object(backup.os, "fstat") as stat, \
             patch.object(backup.os, "close"), \
             patch.object(backup.fcntl, "flock"), \
             patch.object(backup.time, "time", return_value=100000):
            stat.return_value.st_mode = 0o100600
            stat.return_value.st_uid = stat.return_value.st_gid = 0
            stat.return_value.st_nlink = 1
            backup.backup()
            self.assertEqual(len(states), 2)
            self.assertEqual(states[-1]["postgres_at"], 100000)
            pg = next(args for args in calls if "--stdin-from-command" in args)
            self.assertEqual(pg[pg.index("--") + 1:pg.index("--") + 3], ["/usr/bin/env", "-i"])
            self.assertLess(next(i for i, args in enumerate(calls) if "tor-config.tar" in args),
                            next(i for i, args in enumerate(calls) if "tor-pg18.dump" in args))
            calls.clear()
            backup.backup()
            self.assertEqual(calls, [["restic", "snapshots", "--json"]])
            self.assertEqual(len(states), 2)

    def test_units_do_not_gate_application_or_activate_wal(self):
        source = (ROOT / "ops/go-live-postgres-vps.sh").read_text()
        hook = source.split("# TOR_MANAGED_BACKUP_AUTO_BEGIN", 1)[1].split(
            "# TOR_MANAGED_BACKUP_AUTO_END", 1)[0]
        self.assertIn("$forward_release == 1 && $recovery == 0", hook)
        self.assertNotIn("apt-get", hook)
        self.assertNotIn("systemctl restart", hook)
        timer = (ROOT / "ops/backup/tor-managed-backup.timer").read_text()
        self.assertIn("OnCalendar=hourly", timer)
        self.assertIn("Persistent=true", timer)
        self.assertNotIn("tor-web.service", timer)
        self.assertNotIn("archive_mode", (ROOT / "ops/backup/managed-backup.py").read_text())


if __name__ == "__main__":
    unittest.main()
