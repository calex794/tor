"""Protocol transition stays manual-only, verified and fail-closed."""
from contextlib import ExitStack
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch, Mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import install_release_v2 as install

WORKFLOW = (ROOT / ".github/workflows/tor-one-click-release.yml").read_text()
WRAPPER = (ROOT / "ops/one-click-release-v2-wrapper.sh").read_bytes()
V1 = b"#!/bin/bash\n# Installed by ops/bootstrap-one-click-release-vps.sh\n"


class TransitionTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.wrapper = self.root / "helper"
        self.wrapper.write_bytes(V1)
        self.wrapper.chmod(0o755)
        self.backup = self.root / "backup"


    def test_unhealthy_baseline_refuses_before_legacy_helper_mutation(self):
        # All host boundaries are mocked: never use the local machine's
        # actual root files or invoke systemd from the architecture test.
        lock = Mock()
        lock.__enter__ = Mock(return_value=9)
        lock.__exit__ = Mock(return_value=False)
        with patch.object(install, "source_files", return_value={}), \
             patch.object(install.edge, "trusted"), \
             patch.object(install.edge, "read_small", return_value=
                          b"tor-deploy ALL=(root) NOPASSWD: /usr/local/sbin/tor-one-click-release *\n"), \
             patch.object(install.executor, "command"), \
             patch.object(install.executor, "release_lock", return_value=lock), \
             patch.object(install.executor, "require_forward"), \
             patch.object(install.os.path, "lexists", return_value=False), \
             patch.object(install.coordinated, "Journal") as journal, \
             patch.object(install, "require_healthy_baseline",
                          side_effect=install.executor.ExecutorError("readiness failed")), \
             patch.object(install.bundle, "stage") as stage, \
             patch.object(install, "install_helpers") as helpers, \
             patch.object(install, "disable_v1") as disable, \
             patch.object(install, "publish_marker") as marker:
            journal.return_value.load.return_value = None
            with self.assertRaisesRegex(install.executor.ExecutorError, "readiness"):
                install.bootstrap(self.root, "a" * 40,
                                  Path("/etc/nginx/sites-available/pandaolate.conf"), "b" * 64)
            for operation in (stage, helpers, disable, marker):
                operation.assert_not_called()
        self.assertEqual(self.wrapper.read_bytes(), V1)
        self.assertFalse(self.backup.exists())

    def test_baseline_requires_live_identity_and_stable_release(self):
        with patch.object(install.executor, "require_database_policy") as pg, \
             patch.object(install.executor, "AppStore"), \
             patch.object(install.executor, "Application") as application, \
             patch.object(install.unit, "Systemd") as systemd, \
             patch.object(install.unit, "read_current", return_value=None):
            app = application.return_value
            app.current.return_value = "a" * 40
            systemd.return_value.snapshot.return_value = {
                "User": "tor-deploy", "Group": "tor-deploy",
                "WorkingDirectory": "/opt/tor", "FragmentPath": "/etc/systemd/system/tor-web.service",
            }
            self.assertEqual(install.require_healthy_baseline(9), "a" * 40)
            pg.assert_called_once()
            self.assertEqual(app.verify.call_count, 2)
            with self.assertRaisesRegex(install.InstallError, "release changed"):
                install.require_healthy_baseline(9, "b" * 40)
            app.verify.side_effect = install.executor.ExecutorError("readiness failed")
            with self.assertRaisesRegex(install.executor.ExecutorError, "readiness"):
                install.require_healthy_baseline(9)
            app.verify.side_effect = None
            systemd.return_value.snapshot.return_value["User"] = "root"
            with self.assertRaisesRegex(install.unit.UnitError, "identity"):
                install.require_healthy_baseline(9)

    def test_baseline_rechecked_before_swap_and_marker(self):
        source = (ROOT / "tools/install_release_v2.py").read_text()
        body = source.split("def bootstrap(", 1)[1].split("def main(", 1)[0]
        guard = "require_healthy_baseline(lock_fd, baseline)"
        self.assertEqual(body.count(guard), 2)
        self.assertLess(body.index("baseline = require_healthy_baseline(lock_fd)"),
                        body.index("bundle.stage("))
        self.assertLess(body.index(guard), body.index("disable_v1("))
        self.assertLess(body.index("nginx.probe(sha", body.index("disable_v1(")),
                        body.rindex(guard))
        self.assertLess(body.rindex(guard), body.index("publish_marker("))

    def test_bootstrap_ancestry_accepts_pinned_bundle_as_main_advances(self):
        active, release, helper, newer = (letter * 40 for letter in "abcd")
        history = [active, release, helper, newer]
        main = [helper]
        checks = []

        def github(path, params=None):
            if path.endswith("/git/ref/heads/main"):
                checks.append(main[0])
                return {"ref": "refs/heads/main",
                        "object": {"type": "commit", "sha": main[0]}}
            before, after = path.rsplit("/", 1)[1].split("...")
            ahead = history.index(after) - history.index(before)
            return {"base_commit": {"sha": before}, "merge_base_commit": {"sha": before},
                    "status": "ahead" if ahead > 0 else "behind",
                    "ahead_by": max(ahead, 0), "behind_by": max(-ahead, 0)}

        lock = Mock()
        lock.__enter__ = Mock(return_value=9)
        lock.__exit__ = Mock(return_value=False)
        with ExitStack() as stack:
            stack.enter_context(patch.object(install, "STATE", self.root))
            stack.enter_context(patch.object(install, "source_files", return_value={"wrapper.sh": WRAPPER}))
            stack.enter_context(patch.object(install, "require_healthy_baseline", return_value=active))
            stack.enter_context(patch.object(install.edge, "trusted", return_value=Mock(st_mode=0o700)))
            stack.enter_context(patch.object(install.edge, "read_small", return_value=
                b"tor-deploy ALL=(root) NOPASSWD: /usr/local/sbin/tor-one-click-release *\n"))
            stack.enter_context(patch.object(install.executor, "command"))
            stack.enter_context(patch.object(install.executor, "release_lock", return_value=lock))
            stack.enter_context(patch.object(install.executor.ancestry, "public_get", side_effect=github))
            stack.enter_context(patch.object(install.os.path, "lexists", return_value=False))
            journal = stack.enter_context(patch.object(install.coordinated, "Journal"))
            journal.return_value.load.return_value = None
            stage = stack.enter_context(patch.object(install.bundle, "stage",
                side_effect=lambda *args: main.__setitem__(0, newer)))
            verify = stack.enter_context(patch.object(install.bundle, "verify"))
            store = stack.enter_context(patch.object(install.edge, "EdgeStore")).return_value
            store.current = self.root / "edge-current"
            store.locked.return_value = lock
            stack.enter_context(patch.object(install.adoption, "ProductionAdoption"))
            stack.enter_context(patch.object(install.adoption, "checked_vhost",
                return_value=(None, b"legacy")))
            stack.enter_context(patch.object(install.adoption, "hash_bytes", return_value="e" * 64))
            stack.enter_context(patch.object(install.adoption, "render"))
            adopt = stack.enter_context(patch.object(install.adoption, "adopt"))
            helpers = stack.enter_context(patch.object(install, "install_helpers"))
            disable = stack.enter_context(patch.object(install, "disable_v1"))
            marker = stack.enter_context(patch.object(install, "publish_marker"))
            install.bootstrap(self.root, release, Path("/etc/nginx/sites-available/pandaolate.conf"),
                              "e" * 64, helper)
            self.assertEqual(checks, [helper, helper, newer, newer, newer, newer])
            self.assertEqual(stage.call_args.args[2], release)
            self.assertEqual(verify.call_args.args[1], release)
            self.assertEqual(adopt.call_args.args[2], release)
            for op in (helpers, disable, marker):
                op.assert_called_once()

    def test_bootstrap_ancestry_refuses_rollback_and_unapproved_helper(self):
        active, release, helper = (letter * 40 for letter in "abc")
        error = install.executor.ancestry.AncestryError("candidate is not a verified forward descendant")
        with patch.object(install.executor, "require_forward", side_effect=error) as guard:
            with self.assertRaisesRegex(install.InstallError, "release ancestry refused"):
                install.require_bootstrap_ancestry(release, active, helper)
            guard.assert_called_once_with(release, active)
        with patch.object(install.executor, "require_forward", side_effect=[None, error]) as guard:
            with self.assertRaisesRegex(install.InstallError, "helper ancestry refused"):
                install.require_bootstrap_ancestry(release, active, helper)
            self.assertEqual(guard.call_count, 2)
        with patch.object(install.executor, "require_forward", side_effect=OSError("private detail")):
            with self.assertRaisesRegex(install.InstallError, "^release ancestry unavailable: OSError$"):
                install.require_bootstrap_ancestry(release, active, release)
        with patch.object(install.executor, "require_forward") as guard:
            install.require_bootstrap_ancestry(release, active, release)
            guard.assert_called_once_with(release, active)

    def test_ancestry_is_rechecked_before_mutation_and_marker(self):
        source = (ROOT / "tools/install_release_v2.py").read_text()
        body = source.split("def bootstrap(", 1)[1].split("def main(", 1)[0]
        guard = "require_bootstrap_ancestry(sha, baseline, helper_sha)"
        checks = [i for i in range(len(body)) if body.startswith(guard, i)]
        self.assertEqual(len(checks), 3)
        self.assertLess(checks[0], body.index("bundle.stage("))
        self.assertLess(checks[1], body.index("disable_v1("))
        self.assertGreater(checks[2], body.index("nginx.probe(sha", body.index("disable_v1(")))
        self.assertLess(checks[2], body.index("publish_marker("))
        self.assertNotIn("require_main(sha)", body)

    def test_v1_is_backed_up_before_wrapper_swap_and_retry_is_safe(self):
        install.disable_v1(self.wrapper, self.backup, WRAPPER)
        self.assertEqual(self.backup.read_bytes(), V1)
        self.assertEqual(self.backup.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.wrapper.read_bytes(), WRAPPER)
        self.assertEqual(self.wrapper.stat().st_mode & 0o777, 0o755)
        install.disable_v1(self.wrapper, self.backup, WRAPPER)
        self.assertEqual(self.backup.read_bytes(), V1)

    def test_unknown_v1_helper_not_overwritten(self):
        self.wrapper.write_bytes(b"unknown")
        with self.assertRaises(install.InstallError):
            install.disable_v1(self.wrapper, self.backup, WRAPPER)
        self.assertFalse(self.backup.exists())
        self.assertEqual(self.wrapper.read_bytes(), b"unknown")

    def test_wrong_existing_backup_refused(self):
        self.backup.write_bytes(b"wrong")
        self.backup.chmod(0o600)
        with self.assertRaises(install.InstallError):
            install.disable_v1(self.wrapper, self.backup, WRAPPER)
        self.assertEqual(self.wrapper.read_bytes(), V1)

    def test_marker_is_atomic_and_never_overwritten(self):
        marker = self.root / "release-format"
        install.publish_marker(marker)
        self.assertEqual(marker.read_bytes(), b"2\n")
        self.assertEqual(marker.stat().st_mode & 0o777, 0o644)
        with self.assertRaises(install.InstallError):
            install.publish_marker(marker)

    def test_helpers_are_private_immutable_and_idempotent(self):
        files = {name: b"fixture " + name.encode() for name in install.MODULES}
        directory = self.root / "helpers"
        install.install_helpers(directory, files)
        self.assertEqual(directory.stat().st_mode & 0o777, 0o700)
        install.install_helpers(directory, files)
        for name in files:
            self.assertEqual((directory / name).stat().st_mode & 0o777, 0o600)
        files[install.MODULES[0]] = b"changed"
        with self.assertRaises(install.InstallError):
            install.install_helpers(directory, files)

    def test_shell_syntax_and_wrapper_refuses_non_sha(self):
        for path in ("ops/bootstrap-one-click-v2.sh", "ops/one-click-release-v2-wrapper.sh"):
            subprocess.run(["bash", "-n", str(ROOT / path)], check=True)
        for args in ([], ["--recover"], ["a" * 40, "extra"]):
            result = subprocess.run(["bash", str(ROOT / "ops/one-click-release-v2-wrapper.sh"), *args],
                                    capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 2)

    def test_all_workflow_ssh_connections_use_only_pinned_host_keys(self):
        options = [line.strip() for line in WORKFLOW.splitlines()
                   if line.strip().startswith("opts=(")]
        self.assertEqual(len(options), 5)
        self.assertEqual(len(set(options)), 1)
        for required in ("-F /dev/null", "-o GlobalKnownHostsFile=/dev/null",
                         "-o StrictHostKeyChecking=yes", "-o BatchMode=yes",
                         "-o IdentitiesOnly=yes", "-o ConnectTimeout=5",
                         '-o UserKnownHostsFile="$RUNNER_TEMP/tor_known_hosts"'):
            self.assertIn(required, options[0])
        for line in WORKFLOW.splitlines():
            command = line.lstrip()
            if command.startswith(("ssh ", "scp ")) or '=$(ssh ' in command:
                self.assertIn('"${opts[@]}"', command)
        self.assertEqual(WORKFLOW.count('ssh-keygen -F "$TOR_DEPLOY_HOST"'), 5)

    def test_v2_post_activation_checks_actual_tls_readiness(self):
        block = WORKFLOW.split("Проверить установленный SHA", 1)[1].split("      - name:", 1)[0]
        for witness in ("readlink -f /opt/tor/current", "systemctl is-active --quiet tor-web.service",
                        "http://127.0.0.1:3000/readyz", "PG_ACTIVATED",
                        "readlink -f /var/lib/tor-edge/current",
                        "curl --disable -fsS --noproxy '*' --max-time 5 --resolve "
                        "pandaolate.ru:443:127.0.0.1 https://pandaolate.ru/readyz"):
            self.assertLess(block.index(witness), block.index("TOR_DEPLOYED_OK"))
        self.assertNotIn("curl -k", block)
        self.assertNotIn("--insecure", block)

    def test_stage_only_never_enters_privileged_release_or_final_acceptance(self):
        self.assertIn("prepare_v2:\n", WORKFLOW)
        self.assertIn("default: false", WORKFLOW)
        self.assertEqual(WORKFLOW.count("if: inputs.prepare_v2 == false && inputs.export_v2 == false && inputs.stage_only == false"), 2)
        for name in ("Резервная копия PostgreSQL", "Проверить установленный SHA"):
            block = WORKFLOW.split(name, 1)[1].split("      - name:", 1)[0]
            self.assertIn("if: inputs.prepare_v2 == false && inputs.export_v2 == false && inputs.stage_only == false", block)
        self.assertIn("TOR_V2_PREPARED_ONLY", WORKFLOW)

    def test_pending_bootstrap_cannot_downgrade(self):
        self.assertIn('printf "pending-v2\\n"', WORKFLOW)
        self.assertIn('"$protocol" == pending-v2', WORKFLOW)
        self.assertIn('grep -Fxq "# TOR RELEASE PROTOCOL 2" "$helper"', WORKFLOW)

    def test_exact_checkout_real_edge_gate_precedes_v2_transfer(self):
        self.assertLess(WORKFLOW.index("python3 tests/edge/managed_edge_smoke.py"),
                        WORKFLOW.index("Собрать и подписать весь комплект v2"))
        self.assertIn('grep -Fxq "TOR_ONE_CLICK_RELEASE_V2_OK $TARGET_SHA"', WORKFLOW)
        self.assertIn('grep -Fxq "TOR_V2_ALREADY_ACTIVE $TARGET_SHA"', WORKFLOW)

    def test_v2_namespace_and_transport_are_separate(self):
        self.assertIn('if: env.TOR_RELEASE_PROTOCOL == \'v2\'', WORKFLOW)
        self.assertIn('tor-release-v2 "$RUNNER_TEMP/tor-v2/tor-release-manifest-v2"', WORKFLOW)
        self.assertIn("/opt/tor/incoming/v2/$TARGET_SHA", WORKFLOW)
        self.assertIn("TOR_V2_SETUP_REQUIRED: no downgrade to v1", WORKFLOW)
        self.assertLess(WORKFLOW.index("check_one_click_release_ci.py"),
                        WORKFLOW.index("Определить установленный протокол"))
        self.assertNotIn(b"one-click-release-vps.sh", WRAPPER)
        self.assertIn(b"release-format", WRAPPER)
        self.assertIn(b"python3 -I -B", WRAPPER)


if __name__ == "__main__":
    unittest.main()
