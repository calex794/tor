"""Run the browser helper negative controls in the existing rules job."""
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class SharedBrowserFixtures(unittest.TestCase):
    def test_helpers_without_external_services(self):
        subprocess.run(
            ["node", "--test", "tools/browser_auth_fixture.test.cjs",
             "tools/browser_pg_fixture.test.cjs", "tools/browser_private_response.test.cjs"],
            cwd=ROOT, check=True,
        )
