"""DEPLOY-01: execute the actual fixed-list builder and SSH signature verifier."""

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import release_bundle_v2 as bundle

SHA = "a" * 40


class ReleaseBundleTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.repo = self.root / "repo"
        self.bin = self.root / "bin"
        self.bin.mkdir()
        for name in bundle.BINARIES:
            (self.bin / name).write_bytes(("test executable " + name).encode())
        for name, rel in (*bundle.CONFIGS.items(), *bundle.PERIMETER.items()):
            path = self.repo / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(("test asset " + name).encode())
        # A runtime-only setting must never enter the allowlisted release.
        (self.repo / "secrets.env").write_text("test-only-never-package")
        self.key = self.root / "ci_key"
        self.signers = self.root / "allowed_signers"
        self.run_ssh("-t", "ed25519", "-N", "", "-f", str(self.key))
        self.signers.write_text("tor-release " +
                                self.key.with_suffix(".pub").read_text())
        self.inbox = self.root / "inbox"
        bundle.build(self.repo, self.bin, self.inbox, SHA)
        self.sign()

    def run_ssh(self, *args):
        subprocess.run(["ssh-keygen", *args], check=True, timeout=15,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def sign(self, namespace=bundle.NAMESPACE):
        sig = self.inbox / bundle.SIGNATURE
        sig.unlink(missing_ok=True)
        self.run_ssh("-Y", "sign", "-f", str(self.key), "-n", namespace,
                     str(self.inbox / bundle.MANIFEST))

    def stage(self, sha=SHA):
        target = self.root / "verified"
        bundle.stage(self.inbox, target, sha, self.signers)
        return target

    def assert_refused(self, sha=SHA):
        with self.assertRaises((bundle.BundleError, OSError)):
            self.stage(sha)
        self.assertFalse((self.root / "verified").exists())
        self.assertFalse(list(self.root.glob(".tor-bundle-*")))

    def test_signed_bundle_covers_every_file_and_copies_independently(self):
        target = self.stage()
        self.assertEqual(target.stat().st_mode & 0o777, 0o755)
        self.assertEqual(set(p.name for p in target.iterdir()), bundle.FILES)
        self.assertNotIn("secrets.env", bundle.FILES)
        self.assertNotIn("config.json", bundle.FILES)
        hashes = {name: hashlib.sha256((target / name).read_bytes()).hexdigest()
                  for name in bundle.PAYLOAD}
        self.assertEqual((target / bundle.MANIFEST).read_bytes(),
                         bundle.manifest_bytes(SHA, hashes))
        for name in bundle.BINARIES:
            self.assertEqual((target / name).stat().st_mode & 0o777, 0o755)
        for name in bundle.CONFIGS:
            self.assertEqual((target / name).stat().st_mode & 0o777, 0o644)
        shutil.rmtree(self.inbox)
        bundle.verify(target, SHA, self.signers)

    def test_perimeter_is_signed_before_fallback_in_same_v2_entries(self):
        target = self.stage()
        for name, relative in bundle.PERIMETER.items():
            expected = ((self.repo / relative).read_bytes() + b"\n"
                        + (self.repo / bundle.CONFIGS[name]).read_bytes())
            self.assertEqual((target / name).read_bytes(), expected)
        self.assertEqual(set(p.name for p in target.iterdir()), bundle.FILES)

    def test_security_receiver_is_composed_into_signed_go_live(self):
        import base64
        source = self.repo / bundle.SCRIPTS["go-live-postgres-vps.sh"]
        source.write_bytes((ROOT / "ops/go-live-postgres-vps.sh").read_bytes())
        for name in ("provision-receiver.py", "install-release.py",
                     "prepare-rust-metrics.py", "rust-metrics.py", "dashboard-ops.py",
                     "tor-rust-metrics.service", "tor-rust-metrics.timer"):
            target = self.repo / "ops/security" / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes((ROOT / "ops/security" / name).read_bytes())
        shutil.copy2(ROOT / "ops/release-retention.py", self.repo / "ops/release-retention.py")
        for rel in (*bundle.MANAGED_BACKUP_SOURCES.values(), "ops/backup/provision.py"):
            target = self.repo / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / rel, target)
        shutil.rmtree(self.inbox)
        bundle.build(self.repo, self.bin, self.inbox, SHA)
        self.sign()
        target = self.stage()
        script = (target / "go-live-postgres-vps.sh").read_bytes()
        self.assertNotIn(bundle.SECURITY_RECEIVER_MARKER, script)
        receiver = (ROOT / "ops/security/install-release.py").read_bytes()
        self.assertIn(b"b'" + base64.b64encode(receiver)[:76] + b"'", script)
        self.assertIn(b"TOR_SECURITY_RECEIVER", script)
        self.assertNotIn(bundle.RELEASE_RETENTION_MARKER, script)
        self.assertIn(b"tor-release-retention-v1", script)
        self.assertNotIn(bundle.RUST_METRICS_MARKER, script)
        self.assertIn(b"module['prepare_signed']", script)
        for name in ("prepare-rust-metrics.py", "rust-metrics.py",
                     "tor-rust-metrics.service", "tor-rust-metrics.timer"):
            self.assertIn(base64.b64encode((ROOT / "ops/security" / name).read_bytes()), script)
        self.assertLess(script.index(b"# TOR_RUST_METRICS_AUTO_PREPARE_BEGIN"),
                        script.index(b"\nsystemctl restart tor-web.service\n"))
        self.assertLess(script.index(b"\nsystemctl restart tor-web.service\n"),
                        script.index(b"# TOR_RUST_METRICS_AUTO_START_BEGIN"))
        self.assertNotIn(bundle.SECURITY_DASHBOARD_MARKER, script)
        self.assertIn(base64.b64encode((ROOT / "ops/security/dashboard-ops.py").read_bytes()), script)
        self.assertLess(script.index(b"# TOR_SECURITY_DASHBOARD_PREPARE_BEGIN"),
                        script.index(b"\nsystemctl restart tor-web.service\n"))
        self.assertLess(script.index(b"\nsystemctl restart tor-web.service\n"),
                        script.index(b"# TOR_SECURITY_DASHBOARD_START_BEGIN"))
        self.assertNotIn(bundle.MANAGED_BACKUP_MARKER, script)
        for source in (*bundle.MANAGED_BACKUP_SOURCES.values(), "ops/backup/provision.py"):
            self.assertIn(base64.b64encode((ROOT / source).read_bytes()), script)
        self.assertLess(script.index(b"# TOR_RUST_METRICS_AUTO_START_END"),
                        script.index(b"# TOR_MANAGED_BACKUP_AUTO_BEGIN"))
        self.assertIn(b'&& $forward_release == 1 && $recovery == 0', script)
        subprocess.run(["bash", "-n", str(target / "go-live-postgres-vps.sh")],
                       check=True)
        with (self.inbox / "go-live-postgres-vps.sh").open("ab") as out:
            out.write(b"\n# changed receiver\n")
        with self.assertRaises((bundle.BundleError, OSError)):
            bundle.stage(self.inbox, self.root / "bad-receiver", SHA, self.signers)

    def test_security_receiver_missing_source_is_refused(self):
        source = self.repo / bundle.SCRIPTS["go-live-postgres-vps.sh"]
        source.write_bytes((ROOT / "ops/go-live-postgres-vps.sh").read_bytes())
        with self.assertRaises(OSError):
            bundle.build(self.repo, self.bin, self.root / "missing-receiver", SHA)
        self.assertFalse((self.root / "missing-receiver").exists())

    def test_missing_perimeter_source_leaves_no_partial_bundle(self):
        (self.repo / bundle.PERIMETER["nginx-proxy.conf"]).unlink()
        dest = self.root / "missing-perimeter"
        with self.assertRaises(OSError):
            bundle.build(self.repo, self.bin, dest, SHA)
        self.assertFalse(dest.exists())
        self.assertFalse(list(self.root.glob(".tor-bundle-*")))

    def test_tampering_with_signed_perimeter_is_refused(self):
        with (self.inbox / "nginx-proxy.conf").open("ab") as output:
            output.write(b"\n# changed perimeter\n")
        self.assert_refused()

    def test_manifest_is_deterministic_for_same_checkout_and_sha(self):
        another = self.root / "another"
        bundle.build(self.repo, self.bin, another, SHA)
        self.assertEqual((another / bundle.MANIFEST).read_bytes(),
                         (self.inbox / bundle.MANIFEST).read_bytes())

    def test_signed_script_tamper_rejected(self):
        (self.inbox / "go-live-postgres-vps.sh").write_text("tampered")
        self.assert_refused()

    def test_even_signed_inconsistent_migrator_checksum_rejected(self):
        (self.inbox / bundle.MIGRATOR_CHECKSUM).write_text("0" * 64 + "  tor-migrate\n")
        hashes = {name: hashlib.sha256((self.inbox / name).read_bytes()).hexdigest()
                  for name in bundle.PAYLOAD}
        (self.inbox / bundle.MANIFEST).write_bytes(bundle.manifest_bytes(SHA, hashes))
        self.sign()
        self.assert_refused()

    def test_altered_nginx_config_rejected(self):
        (self.inbox / "nginx-server.conf").write_text("tampered")
        self.assert_refused()

    def test_altered_binary_rejected(self):
        (self.inbox / "tor-web").write_text("tampered")
        self.assert_refused()

    def test_different_sha_rejected(self):
        self.assert_refused("b" * 40)

    def test_wrong_signer_rejected(self):
        other = self.root / "other_key"
        self.run_ssh("-t", "ed25519", "-N", "", "-f", str(other))
        self.signers.write_text("tor-release " +
                                other.with_suffix(".pub").read_text())
        self.assert_refused()

    def test_v1_namespace_cannot_authorize_v2(self):
        self.sign(namespace="tor-release")
        self.assert_refused()

    def test_missing_and_unexpected_entry_rejected(self):
        path = self.inbox / "fallback-game.js"
        contents = path.read_bytes()
        path.unlink()
        self.assert_refused()
        path.write_bytes(contents)
        (self.inbox / "unexpected.conf").write_text("not part of package")
        self.assert_refused()

    def test_even_signed_manifest_with_extra_path_is_rejected(self):
        manifest = self.inbox / bundle.MANIFEST
        with manifest.open("ab") as output:
            output.write(b"0" * 64 + b"  ../../etc/nginx/nginx.conf\n")
        self.sign()
        self.assert_refused()

    def test_symlink_and_fifo_rejected_without_reading(self):
        path = self.inbox / "fallback-game.js"
        original = path.read_bytes()
        path.unlink()
        external = self.root / "external"
        external.write_bytes(original)
        path.symlink_to(external)
        self.assert_refused()
        path.unlink()
        os.mkfifo(path)
        self.assert_refused()

    def test_oversized_metadata_rejected(self):
        (self.inbox / bundle.MANIFEST).write_bytes(b"x" * 4097)
        self.assert_refused()

    def test_existing_target_is_never_replaced(self):
        target = self.stage()
        with self.assertRaises(bundle.BundleError):
            self.stage()
        bundle.verify(target, SHA, self.signers)

    def test_untrusted_destination_parent_is_rejected(self):
        shared = self.root / "shared"
        shared.mkdir()
        shared.chmod(0o777)
        with self.assertRaises(bundle.BundleError):
            bundle.stage(self.inbox, shared / "candidate", SHA, self.signers)
        self.assertFalse((shared / "candidate").exists())

    def test_missing_build_source_leaves_no_partial_package(self):
        (self.repo / bundle.EDGE["nginx-server.conf"]).unlink()
        dest = self.root / "broken-build"
        with self.assertRaises(OSError):
            bundle.build(self.repo, self.bin, dest, SHA)
        self.assertFalse(dest.exists())
        self.assertFalse(list(self.root.glob(".tor-bundle-*")))


if __name__ == "__main__":
    unittest.main()
