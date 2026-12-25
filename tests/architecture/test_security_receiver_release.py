"""Test one-click companion receiver provisioning without touching system paths."""

import importlib.util
import os
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "provision_receiver", ROOT / "ops/security/provision-receiver.py")
provision = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(provision)
RECEIVER = (ROOT / "ops/security/install-release.py").read_bytes()


class SecurityReceiverTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.helper = self.root / "helper"
        self.rule = self.root / "rule"
        self.uid, self.gid = os.geteuid(), os.getegid()
        self.checks = []

    def check(self, path=None):
        self.checks.append(path)
        if path is not None:
            self.assertEqual(path.read_bytes(), provision.RULE_BYTES)
            self.assertEqual(path.stat().st_mode & 0o777, 0o440)

    def install(self, check=None):
        return provision.provision(RECEIVER, self.helper, self.rule,
                                   uid=self.uid, gid=self.gid,
                                   check=check or self.check)

    def test_install_and_idempotent_retry(self):
        self.assertFalse(self.install())
        self.assertEqual(self.helper.read_bytes(), RECEIVER)
        self.assertEqual(self.helper.stat().st_mode & 0o777, 0o755)
        self.assertEqual(self.rule.read_bytes(), provision.RULE_BYTES)
        self.assertEqual(self.rule.stat().st_mode & 0o777, 0o440)
        inode = self.helper.stat().st_ino, self.rule.stat().st_ino
        self.assertTrue(self.install())
        self.assertEqual(inode, (self.helper.stat().st_ino, self.rule.stat().st_ino))

    def test_foreign_rule_refuses_before_mutation(self):
        self.rule.write_bytes(b"foreign rule")
        self.rule.chmod(0o440)
        with self.assertRaises(provision.ProvisionError):
            self.install()
        self.assertFalse(self.helper.exists())
        self.assertEqual(self.rule.read_bytes(), b"foreign rule")

    def test_symlink_and_hardlink_refused(self):
        foreign = self.root / "foreign"
        foreign.write_bytes(RECEIVER)
        foreign.chmod(0o755)
        self.helper.symlink_to(foreign)
        with self.assertRaises(provision.ProvisionError):
            self.install()
        self.helper.unlink()
        os.link(foreign, self.helper)
        with self.assertRaises(provision.ProvisionError):
            self.install()
        self.assertFalse(self.rule.exists())

    def test_rule_validation_failure_is_retryable(self):
        def fail(path=None):
            if path is not None:
                raise provision.ProvisionError("test")
        with self.assertRaises(provision.ProvisionError):
            self.install(fail)
        self.assertTrue(self.helper.exists())
        self.assertFalse(self.rule.exists())
        self.assertFalse(self.install())

    def test_global_validation_failure_removes_only_new_rule(self):
        def fail(path=None):
            if path is None and self.rule.exists():
                raise provision.ProvisionError("test")
        with self.assertRaises(provision.ProvisionError):
            self.install(fail)
        self.assertTrue(self.helper.exists())
        self.assertFalse(self.rule.exists())

    def test_normal_signed_activation_gate(self):
        text = (ROOT / "ops/go-live-postgres-vps.sh").read_text()
        hook = text.split("# TOR_SECURITY_LOG_ACCESS_END", 1)[1]
        self.assertIn('if [[ ${TOR_RELEASE_SIGNED_V2:-0} == 1 && '
                      '$forward_release == 1 && $recovery == 0 ]]; then', hook)
        self.assertIn("TOR_SECURITY_RECEIVER_SETUP_INCOMPLETE", hook)
        self.assertIn("if ! /usr/bin/python3 -I -", hook)
        self.assertLess(hook.index("TOR_SECURITY_RECEIVER_SETUP_INCOMPLETE"),
                        hook.index("TOR_PRODUCTION_OK"))


if __name__ == "__main__":
    unittest.main()
