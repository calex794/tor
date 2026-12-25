"""DEPLOY-PERF-01: no substitution, unsafe extraction or unchecked rebuild."""
import copy
import hashlib
import json
from pathlib import Path
import stat
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import release_ci_artifact as artifact

SHA = "a" * 40
LOCK = "b" * 64
RUN = 77
ATTEMPT = 2
REPO_ID = 99
EXPECTED = artifact.identity(SHA, RUN, ATTEMPT, "push", LOCK)
ELF = b"\x7fELF\x02\x01" + b"\x00" * 12 + b"\x3e\x00" + b"test executable"


def metadata():
    return {
        "id": 55, "name": artifact.artifact_name(EXPECTED),
        "size_in_bytes": 1000, "expired": False, "digest": "sha256:" + "c" * 64,
        "workflow_run": {"id": RUN, "head_sha": SHA, "head_branch": "main",
                         "repository_id": REPO_ID, "head_repository_id": REPO_ID},
    }


def run_metadata():
    return {
        "id": RUN, "name": artifact.CI_NAME, "path": artifact.CI_PATH,
        "event": "push", "head_branch": "main", "head_sha": SHA,
        "status": "completed", "conclusion": "success", "run_attempt": 3,
        "repository": {"id": REPO_ID, "full_name": artifact.REPO},
        "head_repository": {"id": REPO_ID, "full_name": artifact.REPO},
    }


def producer():
    return {"name": artifact.JOB, "status": "completed", "conclusion": "success",
            "run_attempt": ATTEMPT,
            "steps": [{"name": artifact.UPLOAD_STEP, "status": "completed",
                       "conclusion": "success"}]}


def api_for(rows, run=None, job=None):
    api = mock.Mock()
    run = run_metadata() if run is None else run
    job = producer() if job is None else job

    def get(path, params=None):
        if path.endswith(f"/runs/{RUN}"):
            return run
        if path.endswith(f"/runs/{RUN}/jobs"):
            return {"total_count": 1, "jobs": [job]}
        if path.endswith(f"/runs/{RUN}/artifacts"):
            return {"total_count": len(rows), "artifacts": rows}
        raise AssertionError(path)
    api.get.side_effect = get
    return api


class ReleaseArtifactTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.directory = self.root / "source"
        self.directory.mkdir()
        for name in artifact.BINARIES:
            (self.directory / name).write_bytes(ELF + name.encode())
        self.records = {name: artifact.binary_record(self.directory / name)
                        for name in artifact.BINARIES}
        self.manifest = {**EXPECTED, "binaries": self.records}
        (self.directory / artifact.MANIFEST).write_text(json.dumps(self.manifest))
        self.audit = mock.patch.object(artifact, "collect", return_value={
            "ci_complete": True,
            "checks": {artifact.CI_NAME: {"state": "verified",
                                          "workflow": "tor-integration.yml",
                                          "run_id": RUN}},
        }).start()
        self.addCleanup(mock.patch.stopall)

    def archive(self, *, extra=None, mutation=None):
        path = self.root / "artifact.zip"
        with zipfile.ZipFile(path, "w") as archive:
            for name in sorted(artifact.FILES):
                value = (self.directory / name).read_bytes()
                if mutation and name == mutation[0]:
                    value = mutation[1]
                archive.writestr(name, value)
            if extra:
                archive.writestr(*extra)
        return path, hashlib.sha256(path.read_bytes()).hexdigest()

    def test_exact_verified_push_and_retained_successful_attempt(self):
        item, expected = artifact.select(api_for([metadata()]), SHA, LOCK)
        self.assertEqual(item["id"], 55)
        self.assertEqual(expected, EXPECTED)
        self.audit.assert_called_once()
        self.assertTrue(self.audit.call_args.kwargs["pinned_main"])

    def test_absence_or_expiry_alone_permits_rebuild(self):
        self.assertIsNone(artifact.select(api_for([]), SHA, LOCK)[0])
        expired = metadata()
        expired["expired"] = True
        self.assertIsNone(artifact.select(api_for([expired]), SHA, LOCK)[0])
        # PR artifacts and unrelated artifacts are not eligible.
        wrong = metadata()
        wrong["name"] = wrong["name"].replace("-push-", "-pull_request-")
        self.assertIsNone(artifact.select(api_for([wrong]), SHA, LOCK)[0])

    def test_wrong_workflow_source_never_permits_rebuild(self):
        for key, value in (("event", "pull_request"), ("head_branch", "feature"),
                           ("head_sha", "d" * 40), ("conclusion", "failure"),
                           ("path", ".github/workflows/other.yml"),
                           ("head_repository", {"id": 123, "full_name": "other/tor"})):
            with self.subTest(key=key):
                run = run_metadata()
                run[key] = value
                with self.assertRaises(artifact.EvidenceError):
                    artifact.select(api_for([], run=run), SHA, LOCK)
        self.audit.return_value["ci_complete"] = False
        with self.assertRaises(artifact.EvidenceError):
            artifact.select(api_for([metadata()]), SHA, LOCK)

    def test_matching_name_with_corruption_or_duplicate_is_fatal(self):
        cases = []
        for field, value in (("digest", ""), ("size_in_bytes", 0), ("expired", "false"),
                             ("workflow_run", {"id": RUN + 1})):
            row = metadata()
            row[field] = value
            cases.append([row])
        cases.append([metadata(), metadata()])
        for rows in cases:
            with self.subTest(rows=rows), self.assertRaises(artifact.EvidenceError):
                artifact.select(api_for(rows), SHA, LOCK)
        job = producer()
        job["steps"][0]["conclusion"] = "skipped"
        with self.assertRaises(artifact.EvidenceError):
            artifact.select(api_for([metadata()], job=job), SHA, LOCK)

    def test_archive_roundtrip_exact_files_and_executable_permissions(self):
        path, checksum = self.archive()
        destination = self.root / "verified"
        result = artifact.extract(path, destination, EXPECTED, checksum)
        self.assertEqual(result, self.records)
        for name in artifact.BINARIES:
            self.assertEqual(stat.S_IMODE((destination / name).stat().st_mode), 0o755)
            self.assertEqual((destination / name).read_bytes(), (self.directory / name).read_bytes())

    def test_archive_digest_and_binary_mutation_refused(self):
        path, checksum = self.archive()
        with self.assertRaises(artifact.EvidenceError):
            artifact.extract(path, self.root / "bad-digest", EXPECTED, "f" * 64)
        path, checksum = self.archive(mutation=("tor-migrate", ELF + b"tampered"))
        with self.assertRaises(artifact.EvidenceError):
            artifact.extract(path, self.root / "changed", EXPECTED, checksum)

    def test_manifest_changes_and_wrong_build_profile_refused(self):
        for index, (field, value) in enumerate((
            ("sha", "d" * 40), ("run_attempt", 1), ("event", "pull_request"),
            ("cargo_lock_sha256", "d" * 64), ("profile", "s3-covers"),
            ("os", "ubuntu-26.04"), ("rust", "1.99.0"),
        )):
            with self.subTest(field=field):
                changed = dict(self.manifest, **{field: value})
                path, checksum = self.archive(
                    mutation=(artifact.MANIFEST, json.dumps(changed).encode()))
                with self.assertRaises(artifact.EvidenceError):
                    artifact.extract(path, self.root / f"changed-{index}", EXPECTED, checksum)

    def test_traversal_and_extra_files_refused_before_extraction(self):
        for index, name in enumerate(("../outside", "/absolute", "secret.env", "nested/file")):
            with self.subTest(name=name):
                path, checksum = self.archive(extra=(name, b"not allowed"))
                dest = self.root / f"unsafe-{index}"
                with self.assertRaises(artifact.EvidenceError):
                    artifact.extract(path, dest, EXPECTED, checksum)
                self.assertFalse(dest.exists())

    def test_symlink_entry_refused(self):
        path, checksum = self.archive()
        with zipfile.ZipFile(path, "w") as archive:
            for name in sorted(artifact.FILES):
                entry = zipfile.ZipInfo(name)
                entry.create_system = 3
                if name == "tor-web":
                    entry.external_attr = (stat.S_IFLNK | 0o777) << 16
                archive.writestr(entry, (self.directory / name).read_bytes())
        with self.assertRaises(artifact.EvidenceError):
            artifact.extract(path, self.root / "symlink", EXPECTED, artifact.digest(path))

    def test_cargo_hardlinks_allowed_only_for_trusted_build(self):
        path = self.directory / "tor-web"
        (self.root / "cargo-link").hardlink_to(path)
        with self.assertRaises(artifact.EvidenceError):
            artifact.binary_record(path)
        self.assertEqual(artifact.binary_record(path, built=True), self.records["tor-web"])

    def test_artifact_receipt_refuses_mutation_before_signing(self):
        target = self.root / "target/release"
        target.mkdir(parents=True)
        for name in artifact.BINARIES:
            (target / name).write_bytes((self.directory / name).read_bytes())
        receipt = self.root / "receipt.json"
        receipt.write_text(json.dumps({"source": "artifact", **self.manifest}))
        with mock.patch.object(artifact, "checkout", return_value=LOCK), \
             mock.patch.object(artifact, "platform_check"), \
             mock.patch.object(artifact, "verify_web") as web:
            artifact.verify_ready(self.root, SHA, receipt)
            web.assert_called_once()
            (target / "tor-trace-store").write_bytes(ELF + b"changed")
            with self.assertRaises(artifact.EvidenceError):
                artifact.verify_ready(self.root, SHA, receipt)
            self.assertEqual(web.call_count, 1)

    def test_production_publish_and_rebuild_are_explicit_and_ordered(self):
        workflows = ROOT / ".github/workflows"
        ci = (workflows / "tor-integration.yml").read_text()
        wrapper = (workflows / "tor-cover-s3.yml").read_text()
        release = (workflows / "tor-one-click-release.yml").read_text()
        for source in (ci, wrapper):
            s3 = source.split("\n  s3-cover-build:\n", 1)[1]
            self.assertLess(s3.index("bash tools/test_tor_production_web_startup.sh"),
                            s3.index("bash tools/build_tor_release_companions.sh"))
            self.assertLess(s3.index("Package exact tested production executables"),
                            s3.index(artifact.UPLOAD_STEP))
            self.assertIn("github.event_name == 'push' && github.ref == 'refs/heads/main'", s3)
            self.assertIn("overwrite: false", s3)
            self.assertIn("retention-days: 3", s3)
        self.assertLess(release.index("check_one_click_release_ci.py"),
                        release.index("release_ci_artifact.py\" fetch"))
        self.assertLess(release.index("release_ci_artifact.py\" fetch"),
                        release.index("Установить SSH"))
        self.assertEqual(release.count("if: steps.production_source.outputs.source == 'rebuild'"), 3)
        self.assertIn("bash tools/test_tor_production_web_startup.sh", release)
        self.assertLess(release.index("TOR_PRODUCTION_ARTIFACT_REBUILD_TESTED"),
                        release.index("release_ci_artifact.py\" verify-web"))
        self.assertLess(release.index("release_ci_artifact.py\" verify-web"),
                        release.index("Собрать и подписать весь комплект v2"))
        self.assertIn("tor-production-artifact-receipt.json", release)
        self.assertNotIn("systemctl restart tor-web.service", release)


if __name__ == "__main__":
    unittest.main()
