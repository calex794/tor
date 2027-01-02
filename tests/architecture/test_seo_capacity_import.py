"""SEO-AUTO: no successful report from untrusted or unsuccessful CI."""
import hashlib
from pathlib import Path
import sys
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import seo_capacity_import as imp

SHA = "a" * 40
NOW = 1800000000
REPOSITORY = {"id": 13, "full_name": "calex794/tor"}
RUN = dict(id=14, name="TOR isolated SEO capacity", path=imp.WORKFLOW_PATH,
           head_sha=SHA, head_branch="main", event="schedule", status="completed",
           conclusion="failure", repository=REPOSITORY, head_repository=REPOSITORY,
           run_attempt=2)
JOB = dict(name="seo-capacity", status="completed", conclusion="success",
           run_id=14, run_attempt=1, head_sha=SHA, completed_at="2027-01-02T00:00:00Z")
META = dict(id=16, name=f"tor-seo-capacity-200000-{SHA}-attempt-1",
            size_in_bytes=100, expired=False, digest="sha256:" + "1" * 64,
            workflow_run=dict(id=14, head_sha=SHA, head_branch="main",
                              repository_id=13, head_repository_id=13))
LOG = (
    "DROP04D_LOAD_PASS chapters=200000 batches=400 seconds=6.0\n"
    "AUTH_READ_SEO_LOAD_PASS catalog=200000 synthetic_dense=200000 real_deliveries=265 index_ms=1\n"
    "SEO_MIXED_SAMPLE rows=200000 verified=256 rate=10.1 needed=1.1\n"
    "SEO_MIXED_LATENCY toc_baseline_p95_us=4 toc_mixed_p95_us=8 refresh_p95_us=45\n"
    "SEO_WORKER cycles=8 stored=33 elapsed_us=100\n"
    "SEO_NEW_PUBLICATION first_cycle_us=56\n"
    "SEO_MOCK_INDEXNOW settled=32 elapsed_us=1000\n"
)


class API:
    def __init__(self, jobs=None, items=None):
        self.jobs = jobs if jobs is not None else [
            dict(name="plan", status="completed", conclusion="success"), JOB,
            dict(name="seo-capacity-million", status="completed", conclusion="failure"),
        ]
        self.items = items if items is not None else [META]

    def get(self, path, params=None):
        if path.endswith("/jobs"):
            return dict(total_count=len(self.jobs), jobs=self.jobs)
        if path.endswith("/artifacts"):
            return dict(total_count=len(self.items), artifacts=self.items)
        raise AssertionError(path)


def archive(root, log=LOG, **changes):
    path = root / "artifact.zip"
    payload = {
        "before.txt": f"phase=before utc=2027-01-01 sha={SHA} chapters=200000 run=14 attempt=1\n",
        "after.txt": f"phase=after utc=2027-01-01 sha={SHA} chapters=200000 run=14 attempt=1\n",
        "sample-receipt.txt": f"SEO_CAPACITY_SAMPLE_PASS sha={SHA} chapters=200000\n",
        "test.log": log,
    }
    payload.update(changes)
    with zipfile.ZipFile(path, "w") as out:
        for name, value in payload.items():
            out.writestr(name, value)
    return path, {**META, "size_in_bytes": path.stat().st_size,
                  "digest": "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()}


class CapacityImport(unittest.TestCase):
    def test_partial_workflow_and_earlier_successful_attempt(self):
        rows = list(imp.candidates(API(), RUN, NOW))
        self.assertEqual(len(rows), 1)
        item, identity, sha, tier = rows[0]
        self.assertEqual((item["id"], identity["attempt"], sha, tier), (16, 1, SHA, 200000))

    def test_failed_or_untrusted_jobs_do_not_authorize_an_artifact(self):
        for run in ({**RUN, "event": "pull_request"}, {**RUN, "head_branch": "other"},
                    {**RUN, "head_repository": {"id": 99, "full_name": "calex794/tor"}},
                    {**RUN, "path": ".github/workflows/other.yml"}):
            with self.subTest(run=run), self.assertRaises(ValueError):
                list(imp.candidates(API(), run, NOW))
        for jobs in ([{**JOB, "conclusion": "failure"}],
                     [dict(name="plan", status="completed", conclusion="failure"), JOB]):
            self.assertEqual(list(imp.candidates(API(jobs=jobs), RUN, NOW)), [])
        for item in ({**META, "digest": None},
                     {**META, "workflow_run": {**META["workflow_run"], "id": 9}}):
            with self.subTest(item=item), self.assertRaises(ValueError):
                list(imp.candidates(API(items=[item]), RUN, NOW))
        with self.assertRaises(ValueError):
            list(imp.candidates(API(items=[META, META]), RUN, NOW))

    def test_verified_zip_and_retention(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path, item = archive(root)
            _, identity, sha, tier = list(imp.candidates(API(items=[item]), RUN, NOW))[0]
            row = imp.unpack(path, root / "decoded", item, identity, sha, tier)
            self.assertEqual(row["sample"]["mixed_us"], 8)
            old = {**row, "run_id": 13, "artifact_id": 15, "measured": row["measured"] - 1}
            older = {**row, "run_id": 12, "artifact_id": 11, "measured": row["measured"] - 2}
            self.assertEqual(imp.retain([old, row, older, row], NOW), [row, old])
            with self.assertRaises(ValueError):
                imp.retain([row, {**row, "digest": "sha256:" + "3" * 64}], NOW)

    def test_reject_unsafe_zip_and_missing_markers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for i, changes in enumerate((
                {"../escape": "not allowed"},
                {"after.txt": "wrong attempt"},
                {"test.log": LOG.replace("real_deliveries=265", "real_deliveries=0")},
                {"test.log": LOG.replace("SEO_MOCK_INDEXNOW", "MISSING")},
            )):
                with self.subTest(changes=changes):
                    path, item = archive(root, **changes)
                    _, identity, sha, tier = list(imp.candidates(API(items=[item]), RUN, NOW))[0]
                    with self.assertRaises(ValueError):
                        imp.unpack(path, root / f"bad{i}", item, identity, sha, tier)
            path, item = archive(root)
            _, identity, sha, tier = list(imp.candidates(API(items=[item]), RUN, NOW))[0]
            path.write_bytes(path.read_bytes() + b"x")
            with self.assertRaises(ValueError):
                imp.unpack(path, root / "bad-digest", item, identity, sha, tier)
            self.assertFalse((root / "escape").exists())

    def test_soak_marker_requires_ten_minutes_and_recovery(self):
        values = {field: 10 for field in imp.SOAK_FIELDS}
        values.update(elapsed_us=600_000_000, reader_rounds=60)
        marker = "SEO_MANAGED_SOAK_PASS seconds=600 " + " ".join(
            f"{k}={values[k]}" for k in imp.SOAK_FIELDS)
        self.assertEqual(imp.parse_soak(marker), values)
        for invalid in (marker.replace("seconds=600", "seconds=1"),
                        marker.replace("elapsed_us=600000000", "elapsed_us=1"),
                        marker.replace("killed_connections=10", "killed_connections=0"),
                        marker + "\n" + marker):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                imp.parse_soak(invalid)

    def test_units_do_not_share_web_or_deploy_credentials(self):
        unit = (ROOT / "ops/seo/tor-seo-capacity-import.service").read_text()
        for fragment in ("User=tor-seo-evidence", "LoadCredential=github.token:",
                         "ProtectSystem=strict", "NoNewPrivileges=yes",
                         "ReadWritePaths=/var/lib/tor-seo/public/capacity-auto"):
            self.assertIn(fragment, unit)
        self.assertNotIn("User=tor-web", unit)
        self.assertNotIn("tor-deploy", unit)
        workflow = (ROOT / ".github/workflows/tor-seo-capacity.yml").read_text()
        self.assertNotIn("seo_capacity_import.py", workflow)


if __name__ == "__main__":
    unittest.main()
