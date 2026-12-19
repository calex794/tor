"""GLOBAL-04A: preserve real browser scenarios and opt-in range reporting."""
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[2]


class GlobalBrowserCoverageTests(unittest.TestCase):
    def test_range_semantics(self):
        subprocess.run(["node", "--test", "tools/global_browser_coverage.test.cjs"],
                       cwd=ROOT, check=True, timeout=30)

    def test_explicit_page_lifecycle(self):
        for name in (
            "visual-smoke", "tor_appearance_browser_smoke", "auth_dialog_browser",
            "reader_visual_smoke", "paid_reader_browser_smoke", "chapter_file_import_browser",
        ):
            with self.subTest(scenario=name):
                source = (ROOT / "tools" / (name + ".cjs")).read_text()
                self.assertEqual(source.count(".newPage("), source.count("await browserCoverage.start("))
                self.assertIn("await browserCoverage.stopBrowser(browser);", source)
                self.assertIn("await browser.close();", source)
                disabled = int(name in {"tor_appearance_browser_smoke", "auth_dialog_browser"})
                self.assertEqual(source.count("javaScriptEnabled: false"), disabled)
                self.assertEqual(source.count("javascriptEnabled: false"), disabled)
                if name == "tor_appearance_browser_smoke":
                    self.assertIn("const noJs = await browser.newContext({ javaScriptEnabled: false,", source)
                    self.assertIn("const page = await noJs.newPage();\n"
                                  "    await browserCoverage.start(page, { javascriptEnabled: false });", source)
                if name == "auth_dialog_browser":
                    self.assertIn("const noJs = await browser.newPage({ javaScriptEnabled: false,", source)
                    self.assertIn("await browserCoverage.start(noJs, { javascriptEnabled: false });", source)

    def test_report_only_after_existing_acceptance(self):
        for filename, scenario in (
            ("visual-smoke.yml", "Browser layout checks and screenshots"),
            ("tor-reader-visual.yml", "Browse chapter, TOC, mobile layout and locked URLs"),
        ):
            with self.subTest(workflow=filename):
                workflow = (ROOT / ".github/workflows" / filename).read_text()
                self.assertLess(workflow.index("Enable Chromium asset coverage"), workflow.index(scenario))
                self.assertLess(workflow.index(scenario), workflow.index("Report executed JavaScript asset ranges"))
                self.assertIn("default: false", workflow)
                self.assertIn("TOR_BROWSER_COVERAGE_DIR", workflow)
                self.assertIn("success() &&", workflow)
                self.assertIn("tor-global-browser-", workflow)
                self.assertNotIn("continue-on-error:", workflow)


if __name__ == "__main__":
    unittest.main()
