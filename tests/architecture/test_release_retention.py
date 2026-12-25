"""Signed-history selection and safe, fixed-path release cleanup."""

import importlib.util
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest

ROOT = Path(__file__).resolve().parents[2]


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, ROOT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


retention = load("release_retention", "ops/release-retention.py")
planner = load("retention_planner", "tools/plan_release_retention.py")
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
