"""DR-AUTO-05: synthetic release/catalog/approval tests, no live remote provider."""
import contextlib
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import types
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("managed_release", ROOT / "ops/backup/managed-release.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)
backup = release.backup
SHA = "a" * 40
MANIFEST = b"signed fixture manifest"
SIGNERS = b"fixture public signer"
RECEIPT = {"schema": 1, "format": "v2", "sha": SHA,
           "manifest_sha256": hashlib.sha256(MANIFEST).hexdigest(),
           "signers_sha256": hashlib.sha256(SIGNERS).hexdigest()}
IDENTIFIER = "1" * 64
NOW = 100000


def row(identifier=IDENTIFIER, receipt=RECEIPT):
    return {"id": identifier, "tags": release.tags(receipt),
            "paths": ["/" + release.filename(receipt)]}


def summary(identifier=IDENTIFIER):
    return (json.dumps({"message_type": "status", "percent_done": 1}) + "\n"
            + json.dumps({"message_type": "summary", "snapshot_id": identifier}) + "\n").encode()


class ManagedReleaseBackup(unittest.TestCase):
    def test_catalog_matches_exact_release_manifest_signer_and_path(self):
        wrong = [
            {"id": "2" * 64, "tags": release.tags(RECEIPT), "paths": ["/wrong.tar"]},
            {**row("3" * 64), "tags": [release.TAG]},
            row("4" * 64, {**RECEIPT, "sha": "b" * 40}),
            row("5" * 64, {**RECEIPT, "manifest_sha256": "0" * 64}),
            row("6" * 64, {**RECEIPT, "signers_sha256": "0" * 64}),
            row("short"),
        ]
        self.assertEqual(release.matching([row(), *wrong], RECEIPT), {IDENTIFIER})
        state = {"approval": "pin", "receipt": RECEIPT, "snapshot": IDENTIFIER}
        self.assertEqual(release.previous_snapshot(state, "pin", RECEIPT, [row()]), IDENTIFIER)
        self.assertIsNone(release.previous_snapshot(state, "pin", RECEIPT, wrong))
        self.assertIsNone(release.previous_snapshot(state, "changed", RECEIPT, [row()]))
        self.assertIsNone(release.previous_snapshot(state, "pin", {**RECEIPT, "sha": "c" * 40}, [row()]))

    def test_new_backup_summary_is_bound_to_new_catalog_id(self):
        other = row("2" * 64)
        self.assertEqual(release.new_snapshot(summary(), [], [row(), other], RECEIPT),
                         IDENTIFIER)
        self.assertEqual(release.new_snapshot(summary(IDENTIFIER[:8]), [], [row()], RECEIPT),
                         IDENTIFIER)
        for raw, before, after in (
            (summary(), [row()], [row()],),
            (summary(), [], [other],),
            (summary(IDENTIFIER[:8]), [], [row(), row(IDENTIFIER[:8] + "2" * 56)],),
            (b'{"message_type":"summary"}\n', [], [row()],),
            (b'{"message_type":"status"}\n', [], [row()],),
        ):
            with self.subTest(raw=raw, before=before, after=after):
                with self.assertRaises(backup.Refused):
                    release.new_snapshot(raw, before, after, RECEIPT)

    def test_unapproved_destination_never_reads_or_uploads_release(self):
        with patch.object(backup, "approved_environment", side_effect=backup.Refused("no approval")), \
             patch.object(release, "observed") as observed, \
             patch.object(backup, "call") as call:
            with self.assertRaises(backup.Refused):
                release.archive()
            observed.assert_not_called()
            call.assert_not_called()

    def test_committed_release_identity_only(self):
        record = types.SimpleNamespace(state="committed", phase="verify", candidate=SHA, mode="normal")
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / SHA
            source.mkdir()
            (source / "manifest").write_bytes(MANIFEST)
            (source / "tor-web").write_bytes(b"fixture")
            journal = Mock()
            journal.path.is_file.return_value = True
            journal.load.return_value = record
            store = Mock()
            store.current.return_value = SHA
            store.release.return_value = source
            executor = types.SimpleNamespace(release_lock=contextlib.nullcontext, AppStore=lambda: store)
            coordinated = types.SimpleNamespace(Journal=lambda: journal)
            bundle = types.SimpleNamespace(FILES={"manifest", "tor-web"}, MANIFEST="manifest",
                                           LIMITS={"manifest": 1000, "tor-web": 1000},
                                           open_directory=contextlib.nullcontext,
                                           read_small=lambda fd, name: (fd / name).read_bytes())
            with patch.object(release, "modules", return_value=(executor, coordinated, bundle)), \
                 patch.object(release, "trusted", side_effect=lambda path, directory=False: path.stat()), \
                 patch.object(backup, "read_file", return_value=SIGNERS):
                self.assertEqual(release.observed()[2], RECEIPT)
                record.state = "active"
                with self.assertRaisesRegex(backup.Refused, "committed_release_missing"):
                    release.observed()
                record.state = "committed"
                store.current.return_value = "b" * 40
                with self.assertRaisesRegex(backup.Refused, "committed_release_missing"):
                    release.observed()
                store.current.return_value = SHA
                (source / "unexpected").write_bytes(b"unknown")
                with self.assertRaisesRegex(backup.Refused, "inventory_mismatch"):
                    release.observed()

    def test_archive_uses_exact_receipt_and_does_not_reupload_healthy_snapshot(self):
        state = {}
        observed = (Path("/fixture"), Mock(), RECEIPT, SIGNERS, 4096)
        with patch.object(backup, "approved_environment", return_value=({"AWS_SECRET_ACCESS_KEY": "fixture"}, "pin")), \
             patch.object(backup, "check_restic"), \
             patch.object(release, "observed", return_value=observed), \
             patch.object(release, "catalog", return_value=[row()]), \
             patch.object(backup, "state_read", side_effect=lambda _: dict(state)), \
             patch.object(backup, "state_write", side_effect=lambda s, _: state.update(s)), \
             patch.object(release, "snapshot_archive", return_value=IDENTIFIER) as upload, \
             patch.object(release.time, "time", return_value=NOW):
            release.archive()
            upload.assert_called_once()
            self.assertEqual(state["snapshot"], IDENTIFIER)
            self.assertEqual(state["receipt"], RECEIPT)
            release.archive()
            upload.assert_called_once()
            self.assertEqual(state["checked_at"], NOW)

    def test_failed_or_missing_catalog_does_not_advance_receipt(self):
        observed = (Path("/fixture"), Mock(), RECEIPT, SIGNERS, 4096)
        with patch.object(backup, "approved_environment", return_value=({}, "pin")), \
             patch.object(backup, "check_restic"), \
             patch.object(release, "observed", return_value=observed), \
             patch.object(release, "catalog", return_value=[]), \
             patch.object(backup, "state_read", return_value={}), \
             patch.object(backup, "state_write") as write, \
             patch.object(release, "snapshot_archive", side_effect=backup.Refused("failed")):
            with self.assertRaises(backup.Refused):
                release.archive()
            write.assert_not_called()

    def test_verified_stage_and_streamed_tar_contract(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stage_root = root / "work"
            stage_root.mkdir()
            tool_dir = root / "tools"
            tool_dir.mkdir()
            tool = tool_dir / "release_bundle_v2.py"
            tool.write_bytes(b"fixture verifier")
            env = {"AWS_SECRET_ACCESS_KEY": "fixture"}
            bundle = Mock()
            bundle.MANIFEST = "manifest"
            bundle.open_directory.side_effect = contextlib.nullcontext
            bundle.read_small.side_effect = lambda fd, name: (fd / name).read_bytes()
            def stage(source, dest, sha, signers):
                self.assertEqual(sha, SHA)
                self.assertEqual(signers.read_bytes(), SIGNERS)
                dest.mkdir()
                (dest / "manifest").write_bytes(MANIFEST)
            bundle.stage.side_effect = stage
            def command(args, **kw):
                self.assertEqual(args[:4], ["restic", "backup", "--json", "--stdin-from-command"])
                self.assertEqual(args[args.index("--") + 1:args.index("--") + 3],
                                 ["/usr/bin/env", "-i"])
                directory = Path(args[args.index("-C") + 1])
                self.assertEqual(set(p.name for p in directory.iterdir()),
                                 {"release-files", "allowed_signers", "receipt.json", "release_bundle_v2.py"})
                self.assertEqual(json.loads((directory / "receipt.json").read_bytes()), RECEIPT)
                self.assertEqual(kw["env"], env)
                self.assertNotIn("fixture", args)
                return summary()
            with patch.object(release, "WORK", stage_root), \
                 patch.object(release, "MODULES", tool_dir), \
                 patch.object(release, "make_work"), \
                 patch.object(release, "reserve"), \
                 patch.object(release, "trusted"), \
                 patch.object(backup, "read_file", return_value=b"fixture verifier") as read, \
                 patch.object(backup, "approved_environment", return_value=(env, "pin")), \
                 patch.object(backup, "call", side_effect=command), \
                 patch.object(release, "catalog", return_value=[row()]):
                self.assertEqual(release.snapshot_archive(env, "pin", root, bundle, RECEIPT,
                                                         SIGNERS, 4096, []), IDENTIFIER)
                read.assert_called_once_with(tool, 0o600)
            self.assertEqual(list(stage_root.iterdir()), [])

    def test_status_changes_when_current_release_or_approval_changes(self):
        state = {"approval": "pin", "receipt": RECEIPT, "snapshot": IDENTIFIER, "checked_at": NOW}
        for pin, receipt, age, expected in (
            ("pin", RECEIPT, 60, "OK"),
            ("pin", {**RECEIPT, "sha": "b" * 40}, 60, "STALE"),
            ("pin", RECEIPT, release.STALE_SECONDS + 1, "STALE"),
            ("changed", RECEIPT, 60, "BLOCKED"),
        ):
            with patch.object(backup, "approved_environment", return_value=({}, pin)), \
                 patch.object(release, "observed", return_value=(None, None, receipt, SIGNERS, 0)), \
                 patch.object(backup, "state_read", return_value=state), \
                 patch.object(release.time, "time", return_value=NOW + age), \
                 patch.object(backup, "call") as command, \
                 contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertEqual(release.status(), 0 if expected == "OK" else 1)
                self.assertIn("RELEASE=" + expected, out.getvalue())
                self.assertIn("remote_restore_not_proved", out.getvalue())
                command.assert_not_called()

    def test_independent_timer_and_no_remote_pruning(self):
        timer = (ROOT / "ops/backup/tor-managed-release-backup.timer").read_text()
        service = (ROOT / "ops/backup/tor-managed-release-backup.service").read_text()
        self.assertIn("OnCalendar=*-*-* *:00/15:00", timer)
        self.assertIn("ReadWritePaths=/run/lock", service)
        self.assertNotIn("Requires=tor-web", service)
        source = (ROOT / "ops/backup/managed-release.py").read_text()
        for forbidden in ('"forget"', '"prune"', '"restore"', "systemctl restart"):
            self.assertNotIn(forbidden, source)


if __name__ == "__main__":
    unittest.main()
