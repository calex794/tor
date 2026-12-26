"""Signed-history selection and safe, fixed-path release cleanup."""

import hashlib
import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, ROOT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


retention = load("release_retention", "ops/release-retention.py")
planner = load("retention_planner", "tools/plan_release_retention.py")
provisioner = load("retention_provisioner", "ops/security/provision-receiver.py")
A, B, C, D, E = (c * 40 for c in "abcde")


class RetentionTests(unittest.TestCase):
    def row(self, sha, number, **overrides):
        return dict(path=planner.WORKFLOW, head_branch="main", event="workflow_dispatch",
                    status="completed", conclusion="success",
                    head_repository={"full_name": planner.REPO},
                    run_number=number, head_sha=sha) | overrides

    def test_only_earlier_successful_real_site_runs(self):
        rows = [self.row(A, 10), self.row(B, 9), self.row(C, 7),
                self.row(D, 8, conclusion="failure"), self.row(E, 11),
                self.row(D, 8, path=".github/workflows/tor-release-maintenance.yml"),
                self.row(B, 6), self.row(D, 8, head_branch="test")]
        self.assertEqual(retention.parse_plan(planner.plan(A, 10, rows)),
                         (A, [B, C]))

    def test_keep_three_with_additional_recovery_and_live_protection(self):
        self.assertEqual(retention.select_keep(A, B, D, [B, C, E],
                                             {A, B, C, D, E}, [E]),
                         {A, B, C, D, E})
        self.assertEqual(retention.select_keep(A, B, B, [B, C, D],
                                             {A, B, C, D}), {A, B, C})
        with self.assertRaises(retention.Refused):
            retention.select_keep(A, B, B, [C], {A, B})

    def test_invalid_or_uncommitted_evidence_refused(self):
        for raw in (b"", b"TOR_RELEASE_RETENTION 1\n" + (A + "\n" + A + "\n").encode(),
                    b"TOR_RELEASE_RETENTION 1\n" + (A + "\n../bad\n").encode()):
            with self.assertRaises(retention.Refused):
                retention.parse_plan(raw)
        for state in ("active", "rolled_back", "outage_stopped"):
            with self.assertRaises(retention.Refused):
                retention.committed(SimpleNamespace(state=state), A)
        with self.assertRaises(retention.Refused):
            retention.committed(SimpleNamespace(state="committed", phase="verify",
                                                candidate=B, mode="normal"), A)
        retention.committed(SimpleNamespace(state="committed", phase="verify",
                                            candidate=A, mode="normal"), A)

    def test_flat_allowlist_rejects_unknown_files_symlinks_and_mounts(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp).resolve() / A
            path.mkdir()
            web = path / "tor-web"
            web.write_bytes(b"fixture")
            web.chmod(0o755)
            uid, gid = os.geteuid(), os.getegid()
            self.assertEqual(retention.app_tree(path, set(), uid, gid), {"tor-web"})
            with self.assertRaises(retention.Refused):
                retention.app_tree(path, {str(path / "tor-web")}, uid, gid)
            unknown = path / "database"
            unknown.write_bytes(b"must not touch")
            with self.assertRaises(retention.Refused):
                retention.app_tree(path, set(), uid, gid)
            unknown.unlink()
            (path / "tor-migrate").symlink_to(web)
            with self.assertRaises(retention.Refused):
                retention.app_tree(path, set(), uid, gid)
            self.assertEqual(web.read_bytes(), b"fixture")

    def test_incoming_comparison_is_exact_across_chunks(self):
        with tempfile.TemporaryDirectory() as temp:
            a, b = Path(temp) / "a", Path(temp) / "b"
            data = b"x" * (retention.COMPARE_CHUNK + 1)
            a.write_bytes(data)
            b.write_bytes(data)
            self.assertTrue(retention.same_bytes(a, b))
            b.write_bytes(data[:-1] + b"y")
            self.assertFalse(retention.same_bytes(a, b))
            b.write_bytes(data[:-1])
            self.assertFalse(retention.same_bytes(a, b))

    def test_per_sha_timeout_does_not_skip_other_checks(self):
        account = SimpleNamespace(pw_uid=1001, pw_gid=1001)
        with patch.object(retention.pwd, "getpwnam", return_value=account), \
             patch.object(retention.time, "monotonic", return_value=10), \
             patch.object(retention.subprocess, "run", side_effect=[
                 subprocess.TimeoutExpired("incoming", 30),
                 SimpleNamespace(returncode=0),
                 SimpleNamespace(returncode=1),
             ]) as run:
            self.assertEqual(retention.clean_incoming_as_deploy({D, B, C}, 100),
                             {B, D})
            self.assertEqual([x.args[0][-1] for x in run.call_args_list], [B, C, D])
            self.assertTrue(all(x.kwargs["timeout"] == 30 for x in run.call_args_list))
            self.assertTrue(all(x.kwargs["user"] == 1001 for x in run.call_args_list))

    def test_budget_expiry_defers_unchecked_shas(self):
        account = SimpleNamespace(pw_uid=1001, pw_gid=1001)
        with patch.object(retention.pwd, "getpwnam", return_value=account), \
             patch.object(retention.time, "monotonic", side_effect=[99, 101]), \
             patch.object(retention.subprocess, "run",
                          return_value=SimpleNamespace(returncode=0)) as run:
            self.assertEqual(retention.clean_incoming_as_deploy({B, C}, 100), {C})
            self.assertEqual(run.call_count, 1)
            self.assertEqual(run.call_args.kwargs["timeout"], 1)

    def test_pruning_isolated_from_incoming_failures(self):
        known = {sha: {"tor-web"} for sha in (A, B, C, D, E)}
        keep = {A, B, C}
        mounts, store = set(), object()
        order = []

        def cleanup(shas, deadline):
            order.append(("incoming", shas))
            self.assertEqual(deadline, 190)
            return {D} if D in shas else {A}

        def prune(root, protected, candidates, mountpoints):
            order.append(("app", protected))
            self.assertEqual(set(candidates) - protected, {E})
            return 1

        def prune_edge(edge_store, protected, mountpoints):
            order.append(("edge", protected))
            return 1, 0

        with patch.object(retention.time, "monotonic", return_value=10), \
             patch.object(retention, "clean_incoming_as_deploy", side_effect=cleanup), \
             patch.object(retention, "prune_apps", side_effect=prune), \
             patch.object(retention, "prune_edge", side_effect=prune_edge):
            self.assertEqual(retention.prune_releases(known, keep, mounts, store),
                             (1, 1, 0, {A, D}))
        self.assertEqual(order, [("incoming", {D, E}), ("app", keep | {D}),
                                 ("edge", keep | {D}), ("incoming", keep)])

    def test_receiver_upgrade_only_from_explicit_approved_bytes(self):
        marker = b'NAMESPACE = "tor-release-retention-v1"'
        old = marker + b"\n# old\n"
        new = marker + b"\n# new\n"
        previous = hashlib.sha256(old).hexdigest()
        with tempfile.TemporaryDirectory() as temp:
            helper, rule = Path(temp) / "helper", Path(temp) / "rule"
            helper.write_bytes(old)
            helper.chmod(0o755)
            rule.write_bytes(b"approved rule\n")
            rule.chmod(0o440)
            options = dict(uid=os.geteuid(), gid=os.getegid(), check=lambda path=None: None,
                           rule_bytes=b"approved rule\n", marker=marker)
            with self.assertRaises(provisioner.ProvisionError):
                provisioner.provision(new, helper, rule, **options)
            with self.assertRaises(provisioner.ProvisionError):
                provisioner.provision(new, helper, rule, approved_previous_sha256="0" * 64,
                                      **options)
            self.assertEqual(helper.read_bytes(), old)
            rule.chmod(0o644)
            with self.assertRaises(provisioner.ProvisionError):
                provisioner.provision(new, helper, rule, approved_previous_sha256=previous,
                                      **options)
            self.assertEqual(helper.read_bytes(), old)
            rule.chmod(0o440)
            self.assertFalse(provisioner.provision(new, helper, rule,
                                                  approved_previous_sha256=previous, **options))
            self.assertEqual(helper.read_bytes(), new)
            self.assertEqual(rule.read_bytes(), b"approved rule\n")
            self.assertTrue(provisioner.provision(new, helper, rule,
                                                 approved_previous_sha256=previous, **options))

    def test_workflow_gates_cleanup_after_https(self):
        workflow = (ROOT / ".github/workflows/tor-one-click-release.yml").read_text()
        block = workflow.split('name: "Очистить устаревшие выпуски', 1)[1]
        block = block.split("      - name:", 1)[0]
        self.assertIn("continue-on-error: true", block)
        self.assertIn("inputs.prepare_v2 == false && inputs.export_v2 == false && inputs.stage_only == false", block)
        self.assertIn("tor-release-retention-v1", block)
        self.assertIn("sudo -n /usr/local/sbin/tor-release-retention", block)
        self.assertLess(workflow.index("TOR_DEPLOYED_OK"), workflow.index(block))
        self.assertNotIn("rm -rf", block)


if __name__ == "__main__":
    unittest.main()
