"""Negative controls for all-screen coverage and checkout-bound receipts."""
import json
from pathlib import Path
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from ui_shell_coverage import shell_coverage
from ui_viewport_coverage import manifest, read_rows


def measurement(family, width):
    """Synthetic geometry for validator tests only. Never used for UI acceptance."""
    standalone = family in {"confirmation", "operator", "reader-standalone"}
    mobile = width <= 800
    gutter = 14 if width <= 640 else 20
    span = min(1344, width - gutter * 2)
    outer = {"x": (width - span) / 2, "width": span}
    shape = dict(documentMain=1, siteHeader=int(not standalone), siteFooter=int(not standalone),
                 account=0, library=0, admin=0, standalone=family == "reader-standalone",
                 readerMarker=family.startswith("reader"), operator=family == "operator",
                 authCard=int(family in {"auth", "confirmation"}), homeMarker=family == "home",
                 contextReturn=family == "task")
    data = dict(shape=shape, viewportWidth=width, body={"x": 0, "width": width},
                clientWidth=width, scrollWidth=width, mainPresent=True, scrollbarGutter="stable",
                gutter=gutter, header=None if standalone else outer, footer=None if standalone else outer,
                operator=shape["operator"], standaloneReader=shape["standalone"],
                authCard=outer if shape["authCard"] else None, shells=[], readers=[])
    if family == "operator":
        data.update(operatorMain=outer, operatorHeader=outer, operatorFooter=outer)
    if family == "moderation":
        shape.update(moderation=1, moderationNav=1)
    if family in {"account", "library", "admin"}:
        for part in ("", "Main", "Nav", "Current"):
            shape[family + part] = 1
        shape[family + "Back"] = True
        shape[family + "Toggle"] = mobile
    if family in {"account", "library", "admin"}:
        if family != "admin":
            shape.update(workspaceColumns=True, accountAdminLinks=0, libraryResults=int(family == "library"))
            shape[family + "Sidebar"] = 1
            shape[family + "ParentCurrent"] = True
        nav, gap = (215, 16) if width <= 1100 else (238, 24)
        data.update(workspace=outer,
                    sidebar=outer if mobile else dict(x=outer["x"], width=nav),
                    content=outer if mobile else dict(x=outer["x"] + nav + gap, width=span - nav - gap),
                    vertical=dict(headingTop=0, inlineTop=0, settingsReturn=True, footerReturn=True,
                                  framedEmptyStates=0,
                                  top=20 if mobile else 32, bottomPadding=56, sidebarTop=0,
                                  contentTop=72 if mobile else 0, mobileGap=16 if mobile else -56,
                                  atTop=True))
        if width == 1440:
            data["breakpoints"] = [measurement(family, w) for w in (320, 768, 800, 801, 1024, 1100, 1101)]
    if family in {"public", "home"}:
        data.update(scrollAtTop=True, profileEmptyErrors=0)
        if width == 1440:
            data["breakpoints"] = [measurement(family, w) for w in (320, 768, 800, 801, 1024, 1100, 1101)]
    return data


class ShellCoverageTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.log = Path(self.temp.name) / "tor-shell-audit.log"
        self.sha = "a" * 40
        self.run = "42"
        self.families = {r["screen_id"]: r["family"] for r in read_rows("shell-contract.tsv")}

    def write(self, records):
        self.log.write_text("".join("TOR_SHELL_AUDIT " + json.dumps(r) + "\n"
                                    for r in records), encoding="utf-8")

    def record(self, screen, width, issues=()):
        return {"screen": screen, "width": width, "family": self.families[screen],
                "sha": self.sha, "run": self.run, "issues": list(issues),
                "result": "fail" if issues else "pass",
                "geometry": measurement(self.families[screen], width)}

    def check(self):
        return shell_coverage([self.log], self.sha, self.run)

    def test_all_registered_pairs_required_and_failure_not_overwritten(self):
        records = [self.record(row["screen_id"], width)
                   for row in manifest() for width in (1440, 390)]
        self.write(records)
        expected, passed, failed, missing, _, complete = self.check()
        self.assertEqual(expected, passed)
        self.assertFalse(failed or missing)
        self.assertEqual(complete, len(manifest()))
        removed = records.pop()
        self.write(records)
        self.assertEqual(self.check()[3], {(removed["screen"], removed["width"])})
        self.write(records + [removed, self.record("GET /library/shared", 390, ["library-shell"])])
        self.assertEqual(self.check()[2], {("GET /library/shared", 390)})

    def test_stale_foreign_unknown_and_malformed_receipts_refused(self):
        row = self.record("GET /me/library", 1440)
        for key, value in (("sha", "b"*40), ("run", "43"), ("family", "public"),
                           ("screen", "GET /unknown"), ("width", 320), ("issues", ["hidden"])):
            with self.subTest(key=key):
                self.write([{**row, key: value}])
                with self.assertRaises(ValueError):
                    self.check()

    def test_empty_or_inconsistent_pass_never_counts_even_in_local_log_mode(self):
        for key, value in (("shape", {}), ("body", None), ("header", {"x": 0, "width": 1}),
                           ("footer", {}), ("vertical", None), ("content", None),
                           ("viewportWidth", 390), ("clientWidth", 0), ("scrollWidth", 1450),
                           ("gutter", 14), ("breakpoints", []), ("standaloneReader", True)):
            with self.subTest(key=key):
                row = self.record("GET /me", 1440)
                row["geometry"][key] = value
                self.write([row])
                with self.assertRaises(ValueError):
                    self.check()
        row["geometry"] = {"shape": {}}
        self.write([row, self.record("GET /me", 1440)])
        with self.assertRaises(ValueError):
            shell_coverage([self.log])

    def test_all_workspace_samples_replayed_and_not_just_counted(self):
        for screen in ("GET /me/library", "GET /me/books/{id}/settings/covers",
                       "GET /odmen", "GET /odmen/support/{id}"):
            for mutation in ("duplicate", "overflow", "missing", "grid", "top", "nav", "scroll"):
                with self.subTest(screen=screen, mutation=mutation):
                    row = self.record(screen, 1440)
                    samples = row["geometry"]["breakpoints"]
                    if mutation == "duplicate":
                        samples[0] = samples[1]
                    elif mutation == "overflow":
                        samples[0]["scrollWidth"] = 420
                    elif mutation == "missing":
                        samples.pop()
                    elif mutation == "grid":
                        samples[3]["sidebar"]["width"] = 238
                    elif mutation == "top":
                        samples[2]["vertical"]["top"] = 32
                    elif mutation == "nav":
                        samples[0]["shape"][row["family"] + "Toggle"] = False
                    else:
                        samples[-1]["vertical"]["atTop"] = False
                    self.write([row])
                    with self.assertRaisesRegex(ValueError, "unsubstantiated pass"):
                        self.check()

    def test_moderation_admin_geometry_is_not_exempt(self):
        row = self.record("GET /moderation/covers", 1440)
        data = measurement("admin", 1440)
        data.pop("breakpoints")
        row["geometry"] = data
        self.write([row])
        self.assertIn((row["screen"], 1440), self.check()[1])
        data["vertical"]["top"] = 20
        self.write([row])
        with self.assertRaisesRegex(ValueError, "workspace-top"):
            self.check()

    def test_public_breakpoints_reject_overflow_and_missing_samples(self):
        for screen in ("GET /", "GET /catalog", "GET /users/{display_name}"):
            row = self.record(screen, 1440)
            row["geometry"]["breakpoints"][0]["scrollWidth"] = 9999
            self.write([row])
            with self.assertRaisesRegex(ValueError, "horizontal-overflow"):
                self.check()
            row = self.record(screen, 1440)
            row["geometry"]["breakpoints"].pop()
            self.write([row])
            with self.assertRaisesRegex(ValueError, "breakpoint-coverage"):
                self.check()

    def test_public_profile_rejects_nested_empty_card(self):
        row = self.record("GET /users/{display_name}", 390)
        row["geometry"]["profileEmptyErrors"] = 1
        self.write([row])
        with self.assertRaisesRegex(ValueError, "profile-empty-state"):
            self.check()

    def test_password_change_has_no_empty_login_illustration_space(self):
        for width, offset in ((390, None), (1440, 206)):
            row = self.record("GET /me/settings/password", width)
            row["geometry"]["vertical"]["headingTop"] = offset
            self.write([row])
            with self.assertRaisesRegex(ValueError, "settings-heading-top"):
                self.check()
        row = self.record("GET /me/settings/password", 1440)
        row["geometry"]["breakpoints"][0]["vertical"]["headingTop"] = 170
        self.write([row])
        with self.assertRaisesRegex(ValueError, "viewport-320-settings-heading-top"):
            self.check()

    def test_workspace_rejects_repeated_frames_and_misplaced_editor_headers(self):
        for screen, field, value, issue in (
            ("/me/books/{id}/settings/sources", "settingsReturn", False, "book-settings-return"),
            ("/me/books/{id}/settings/origin", "footerReturn", False, "book-settings-return"),
            ("/me/books/{id}/settings/access-level", "inlineTop", 20, "settings-heading-top"),
            ("/me/books/{id}/settings/delete", "headingTop", None, "settings-heading-top"),
            ("/me/books/{id}/chapters/import", "headingTop", 32, "settings-heading-top"),
            ("/personal-books/new", "headingTop", 27, "settings-heading-top"),
            ("/mail/group-transfers", "framedEmptyStates", 2, "nested-empty-frame"),
            ("/me/purchases", "framedEmptyStates", 1, "nested-empty-frame"),
        ):
            with self.subTest(screen=screen):
                row = self.record("GET " + screen, 1440)
                row["geometry"]["breakpoints"][3]["vertical"][field] = value
                self.write([row])
                with self.assertRaisesRegex(ValueError, "viewport-801-" + issue):
                    self.check()

    def test_gate_is_wired_into_real_browser_jobs_and_preflight(self):
        workflow = (ROOT / ".github/workflows/tor-integration.yml").read_text(encoding="utf-8")
        self.assertIn("node --test tools/ui_shell_contract.test.cjs", workflow)
        self.assertIn("test_ui_shell_coverage.py", workflow)
        self.assertIn("pattern: tor-ui-shell-*", workflow)
        self.assertIn(' --sha "$GITHUB_SHA" --run "$GITHUB_RUN_ID"', workflow)
        for job in ("postgres-runtime", "pg-rec-browser", "pg-reading-analytics",
                    "reader-browser", "visual", "author-cover", "s3-cover-build", "paid-private-e2e"):
            block = workflow.split("\n  " + job + ":\n", 1)[1]
            import re
            block = re.split(r"\n  [a-z0-9-]+:\n", block, maxsplit=1)[0]
            self.assertIn("Retain redacted HTML shell audit receipts", block, job)
            self.assertIn("overwrite: true", block, job)


if __name__ == "__main__":
    unittest.main()
