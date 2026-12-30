"""DR-AUTO-02: no real production credentials, rclone, or storage in unit tests."""
import contextlib
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("objects", ROOT / "ops/backup/managed-objects.py")
objects = importlib.util.module_from_spec(spec)
spec.loader.exec_module(objects)
backup = objects.backup
CONFIG = (
    "TOR_DR_PRIMARY_REMOTE=tor-primary-ro:tore\n"
    "TOR_DR_OFFSITE_REMOTE=tor-offsite-crypt:tor\n"
    "TOR_DR_RCLONE_CONFIG=/etc/tor/offsite-rclone.conf\n"
    "TOR_DR_AGE_RECIPIENT=age1" + "a" * 58 + "\n"
    "TOR_DR_SECRET_BUNDLE=/etc/tor/offsite-recovery-keys.bundle\n"
).encode()
APP = b"TOR_FREE_S3_BUCKET=tore\nTOR_COVER_S3_BUCKET=tore\n"
REMOTE = {
    "tor-primary-ro": {"type": "s3", "endpoint": "https://primary.example",
                       "access_key_id": "read-only", "secret_access_key": "test-reader"},
    "tor-offsite-crypt": {"type": "crypt", "remote": "offsite:independent/tor",
                         "password": "fixture-password"},
    "offsite": {"type": "s3", "endpoint": "https://backup.example",
                "access_key_id": "write-only", "secret_access_key": "test-writer"},
}
KEYS = b"synthetic-key-bundle"
RECEIPT = b"TOR_DR03_S3_AND_KEYS_OFFSITE_OK recovery-keys/20261228T120000Z-0123456789abcdef.age\n"


class ManagedObjects(unittest.TestCase):
    def test_strict_configuration_and_bucket_coverage(self):
        self.assertEqual(objects.parse(CONFIG)["TOR_DR_PRIMARY_REMOTE"], "tor-primary-ro:tore")
        self.assertEqual(objects.live_buckets([APP]), {"tore"})
        self.assertEqual(objects.live_buckets([APP, b"TOR_PAID_S3_BUCKET=another\n"]),
                         {"tore", "another"})
        for raw in (CONFIG + b"OTHER=unsafe\n",
                    CONFIG.replace(b"tor-primary-ro:tore", b"tor-primary-ro:tore/prefix"),
                    CONFIG.replace(b"tor-offsite-crypt:tor", b"tor-offsite-crypt:../tor"),
                    CONFIG.replace(b"/etc/tor/offsite-rclone.conf", b"/etc/shadow"),
                    CONFIG + b"TOR_DR_SECRET_BUNDLE=/etc/shadow\n"):
            with self.subTest(raw=raw):
                with self.assertRaises(backup.Refused):
                    objects.parse(raw)
        with self.assertRaisesRegex(backup.Refused, "ambiguous_live_bucket"):
            objects.live_buckets([APP, APP])

    def test_approval_is_required_before_any_command(self):
        with patch.object(objects.os.path, "lexists", return_value=False), \
             patch.object(backup, "call") as command:
            with self.assertRaisesRegex(backup.Refused, "not_approved"):
                objects.objects()
            command.assert_not_called()

    def test_pin_covers_config_credentials_recipient_and_keys(self):
        remotes = json.dumps(REMOTE).encode()
        pin = hashlib.sha256(CONFIG + b"\0" + remotes + b"\0" + KEYS).hexdigest()
        files = {
            objects.CONFIG: CONFIG, objects.RCLONE: remotes, objects.KEYS: KEYS,
            objects.APPROVAL: (pin + "\n").encode(),
            objects.ROOT / "tor-app.env": APP,
        }
        with patch.object(objects.os.path, "lexists", side_effect=lambda path: path in files), \
             patch.object(backup, "read_file", side_effect=lambda path, mode: files[path]):
            self.assertEqual(objects.approved()[3], pin)
            for path, changed in ((objects.CONFIG, CONFIG.replace(b"age1a", b"age1b")),
                                  (objects.RCLONE, remotes + b" "),
                                  (objects.KEYS, b"replacement")):
                before = files[path]
                files[path] = changed
                with self.assertRaisesRegex(backup.Refused, "approval_changed"):
                    objects.approved()
                files[path] = before
            files[objects.ROOT / "tor-runtime.env"] = b"TOR_PAID_S3_BUCKET=another\n"
            with self.assertRaisesRegex(backup.Refused, "coverage_unproved"):
                objects.approved()

    def test_remote_boundary(self):
        cfg = objects.parse(CONFIG)
        objects.check_remotes(cfg, REMOTE)
        cases = (
            ("tor-offsite-crypt", "remote", "tor-primary-ro:independent"),
            ("tor-offsite-crypt", "remote", "offsite:tore"),
            ("tor-offsite-crypt", "no_data_encryption", "true"),
            ("tor-offsite-crypt", "filename_encryption", "off"),
            ("offsite", "type", "local"),
            ("offsite", "endpoint", "http://backup.example"),
            ("offsite", "no_check_certificate", "true"),
            ("offsite", "env_auth", "true"),
            ("offsite", "access_key_id", "read-only"),
            ("offsite", "secret_access_key", "test-reader"),
        )
        for name, key, value in cases:
            with self.subTest(name=name, key=key, value=value):
                changed = json.loads(json.dumps(REMOTE))
                changed[name][key] = value
                with self.assertRaises(backup.Refused):
                    objects.check_remotes(cfg, changed)

    def test_daily_verification_is_separate_from_hourly_copy(self):
        state = {"approval": "pin", "verified_at": 100000, "copied_at": 100000}
        self.assertFalse(objects.full_due(103600, state, "pin"))
        self.assertTrue(objects.full_due(100000 + objects.DAY, state, "pin"))
        self.assertTrue(objects.full_due(103600, state, "new-pin"))
        self.assertTrue(objects.full_due(99999, state, "pin"))
        self.assertTrue(objects.full_due(100000, {}, "pin"))
        self.assertEqual(objects.component(103600, state, "pin", "copied_at", 7200), "OK")
        self.assertEqual(objects.component(107201, state, "pin", "copied_at", 7200), "STALE")
        self.assertEqual(objects.component(103600, state, "new-pin", "copied_at", 7200), "BLOCKED")
        self.assertEqual(objects.component(103600, {}, "pin", "copied_at", 7200), "STALE")

    def test_copy_only_does_not_claim_verified_or_advance_on_failure(self):
        # Exercise the actual wrapper with only synthetic temp files.
        state = {}
        cfg = objects.parse(CONFIG)
        remotes = json.dumps(REMOTE).encode()
        result = RECEIPT
        commands = []
        def call(args, **kw):
            commands.append(args)
            if args[0] == "stat":
                return b"tmpfs\n"
            if args[0] == "rclone":
                return remotes
            self.assertEqual(args[0], "bash")
            env = kw["env"]
            self.assertEqual(Path(env["TOR_DR_RCLONE_CONFIG"]).read_bytes(), remotes)
            self.assertEqual(Path(env["TOR_DR_SECRET_BUNDLE"]).read_bytes(), KEYS)
            if result is None:
                raise backup.Refused("object_backup_failed")
            return result
        with tempfile.TemporaryDirectory() as tmp:
            work = Path(tmp)
            # No real UID or tmpfs requirement in synthetic tests.
            real_stat = Path.stat
            class Stat:
                st_uid = st_gid = 0
                st_mode = 0o40700
            def fake_stat(path, *args, **kwargs):
                return Stat() if path == work else real_stat(path, *args, **kwargs)
            with patch.object(objects, "WORK", work), \
                 patch.object(Path, "stat", fake_stat), \
                 patch.object(objects, "approved", return_value=(cfg, remotes, KEYS, "pin")), \
                 patch.object(backup, "state_read", side_effect=lambda _: dict(state)), \
                 patch.object(backup, "state_write", side_effect=lambda new, _: state.update(new)), \
                 patch.object(backup, "call", side_effect=call), \
                 patch.object(objects.time, "time", return_value=100000) as clock:
                objects.objects()
                self.assertEqual(commands[-1][-1], "--managed-verify")
                self.assertEqual(state["verified_at"], 100000)
                self.assertEqual(state["copied_at"], 100000)
                self.assertTrue(state["key_archive"].endswith(".age"))
                clock.return_value = 103600
                result = b"TOR_DR03_S3_COPY_OK\n"
                objects.objects()
                self.assertEqual(commands[-1][-1], "--managed-copy")
                self.assertEqual(state["verified_at"], 100000)
                self.assertEqual(state["copied_at"], 103600)
                clock.return_value = 107200
                result = None
                with self.assertRaises(backup.Refused):
                    objects.objects()
                self.assertEqual(state["copied_at"], 103600)
                self.assertEqual(list(work.iterdir()), [])

    def test_local_status_reports_changed_configuration(self):
        now = 100000
        def read(name):
            if name == objects.STATE_NAME:
                return {"approval": "objects", "copied_at": now, "verified_at": now}
            return {"approval": "pg", "configuration_at": now,
                    "configuration_sha256": "old", "postgres_at": now}
        with patch.object(backup, "approved_environment", return_value=({}, "pg")), \
             patch.object(objects, "approved", return_value=({}, b"", b"", "objects")), \
             patch.object(backup, "state_read", side_effect=read), \
             patch.object(backup, "configuration_archive", return_value=b"changed"), \
             patch.object(objects.time, "time", return_value=now), \
             patch.object(backup, "call") as command, \
             contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(objects.status(), 1)
            command.assert_not_called()
            self.assertIn("CONFIG=STALE", out.getvalue())
            self.assertIn("POSTGRES=OK", out.getvalue())
            self.assertIn("S3_COPY=OK", out.getvalue())
            self.assertIn("S3_VERIFY=OK", out.getvalue())

    def test_timer_and_copy_contract(self):
        source = (ROOT / "ops/backup-s3-offsite.sh").read_text()
        self.assertIn("TOR_DR03_S3_COPY_OK", source)
        self.assertLess(source.index("--immutable --transfers"), source.index("TOR_DR03_S3_COPY_OK"))
        self.assertLess(source.index("TOR_DR03_S3_COPY_OK"), source.index("--download --one-way"))
        self.assertNotIn("rclone sync", source)
        self.assertNotIn("rclone delete", source)
        timer = (ROOT / "ops/backup/tor-managed-objects.timer").read_text()
        self.assertIn("OnCalendar=hourly", timer)
        self.assertIn("Persistent=true", timer)
        self.assertNotIn("tor-web.service", timer)
        self.assertIn("tor-managed-objects.timer",
                      (ROOT / "ops/backup/provision.py").read_text())


if __name__ == "__main__":
    unittest.main()
