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

    def test_extended_real_postgres_page_lifecycle(self):
        for name, pages, disabled in (
            ("br060_archive_browser_pg", 5, 0),
            ("author_chapter_visual_smoke", 3, 0),
            ("editorial_pg_browser", 3, 1),
        ):
            with self.subTest(scenario=name):
                source = (ROOT / "tools" / (name + ".cjs")).read_text()
                self.assertEqual(source.count(".newPage("), pages)
                self.assertEqual(source.count("await browserCoverage.start("), pages)
                self.assertEqual(source.count("javascriptEnabled: false"), disabled)
                self.assertIn("await browser.close();", source)
        archive = (ROOT / "tools/br060_archive_browser_pg.cjs").read_text()
        self.assertIn("await browserCoverage.stopContext(readerContext);\n"
                      "    await readerContext.close();", archive)
        self.assertLess(archive.index("await browserCoverage.stopBrowser(browser);"),
                        archive.index("BR-060 PASS:"))
        author = (ROOT / "tools/author_chapter_visual_smoke.cjs").read_text()
        self.assertIn("await browserCoverage.stopContext(guestContext);\n"
                      "        await browserCoverage.stopContext(readerContext);\n"
                      "      } finally {", author)
        self.assertIn("await browserCoverage.stopContext(context);\n"
                      "      await context.close();", author)
        editorial = (ROOT / "tools/editorial_pg_browser.cjs").read_text()
        self.assertIn("await browserCoverage.start(page, { javascriptEnabled: false });", editorial)
        self.assertIn("await browserCoverage.stopContext(visual);\n"
                      "   await visual.close();", editorial)
        self.assertIn("await browserCoverage.stopContext(guest);\n"
                      "  await guest.close();", editorial)
        for workflow in ("tor-integration.yml", "tor-reader-visual.yml"):
            text = (ROOT / ".github/workflows" / workflow).read_text()
            start = text.index("Enable Chromium asset coverage")
            end = text.index("Report executed JavaScript asset ranges", start)
            for name in ("br060_archive_browser_pg", "author_chapter_visual_smoke", "editorial_pg_browser"):
                self.assertIn("tools/" + name + ".cjs", text[start:end])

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
