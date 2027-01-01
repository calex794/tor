import importlib.util
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("evidence", ROOT / "tools/seo_evidence.py")
e = importlib.util.module_from_spec(spec)
spec.loader.exec_module(e)


class Evidence(unittest.TestCase):
    def test_comparison_requires_same_provider_and_scope(self):
        old = e.coverage("google", 999999, 100, 84, None, 1000000)
        new = e.coverage("google", 1000000, 100, 0, old, 1000000)
        self.assertEqual(new["previous"]["indexed"], 84)
        for provider, measured, count in (("yandex", 1000000, 90), ("google", 999999, 80),
                                          ("google", 1000001, 0), ("google", 1000000, 101)):
            with self.assertRaises(ValueError):
                e.coverage(provider, measured, 100, count, old, 1000000)

    def test_capacity_requires_complete_same_build_receipt(self):
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            sha = "1" * 40
            (d / "before.txt").write_text(f"phase=before utc=2027-01-01 sha={sha} chapters=200000 run=2 attempt=1\n")
            (d / "sample-receipt.txt").write_text(f"SEO_CAPACITY_SAMPLE_PASS sha={sha} chapters=200000\n")
            log = ("SEO_MIXED_SAMPLE rows=200000 verified=256 rate=10.1 needed=1.1\n"
                   "SEO_MIXED_LATENCY toc_baseline_p95_us=4 toc_mixed_p95_us=8 refresh_p95_us=45\n"
                   "SEO_WORKER cycles=8 stored=33 elapsed_us=100\n"
                   "SEO_NEW_PUBLICATION first_cycle_us=56\n")
            (d / "test.log").write_text(log)
            with self.assertRaises(ValueError):
                e.capacity(d)
            (d / "test.log").write_text(log + "SEO_MOCK_INDEXNOW settled=32 elapsed_us=1000\n")
            self.assertEqual(e.capacity(d)["mixed_us"], 8)
            (d / "before.txt").write_text((d / "before.txt").read_text().replace(sha, "2" * 40))
            with self.assertRaises(ValueError):
                e.capacity(d)


if __name__ == "__main__":
    unittest.main()
