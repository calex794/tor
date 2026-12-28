"""Exercise the actual S034 retry helper with an offline virtual clock."""
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]


class S034RevokedGrantRetryTests(unittest.TestCase):
    def test_browser_calls_real_helper_and_negative_controls_pass(self):
        browser = (ROOT / "tools/s034_single_paid_browser.cjs").read_text()
        self.assertIn('require("./s034_revoked_grant_retry.cjs")', browser)
        self.assertEqual(browser.count("await verifyRevokedGrant("), 2)
        self.assertNotIn("setTimeout(resolve, 61000)", browser)
        subprocess.run(["node", "--test", "tools/s034_revoked_grant_retry.test.cjs"],
                       cwd=ROOT, check=True, timeout=15)
