"""ENOT-00: every registered RIL binding must have a visual inventory disposition."""
import csv
import json
import re
import sys
import unittest
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
INVENTORY = ROOT / "docs/ui/inventory"
sys.path.insert(0, str(ROOT / "tools"))
from ui_viewport_coverage import manifest, missing_pairs
KINDS = {"api", "asset", "data", "image", "redirect", "service", "screen", "action_review"}
STATUSES = {"not_reviewed", "static_review", "gap", "visual_review", "visual_gap"}
KEYS = ("method", "template", "source", "handler")


def read_tsv(name):
    with (INVENTORY / name).open(encoding="utf-8", newline="") as stream:
        return list(csv.DictReader(stream, delimiter="\t"))


def validate(ril, routes, screens):
    errors = []
    expected = Counter(tuple(row[k] for k in KEYS) for row in ril)
    actual = Counter(tuple(row[k] for k in KEYS) for row in routes)
    if expected != actual:
        errors.append("RIL coverage drift: missing %s; stale %s" %
                      (list((expected - actual).elements()), list((actual - expected).elements())))
    ids = Counter(row["screen_id"] for row in screens)
    if any(n != 1 for n in ids.values()):
        errors.append("duplicate screen ID")
    referenced = set()
    for row in routes:
        kind, screen = row["kind"], row["screen_id"]
        if kind not in KINDS:
            errors.append("unknown route disposition: " + kind)
        if kind == "screen":
            referenced.add(screen)
            if screen not in ids or not screen.startswith(row["method"] + " "):
                errors.append("invalid screen mapping: " + row["template"])
        elif screen:
            errors.append("non-screen points to screen: " + row["template"])
    if referenced != set(ids):
        errors.append("orphaned screen record")
    for row in screens:
        status, score = row["status"], row["estimate_percent"]
        if not row["title"] or status not in STATUSES:
            errors.append("missing title or invalid review status: " + row["screen_id"])
        if score and (not score.isdecimal() or not 0 <= int(score) <= 100):
            errors.append("invalid estimate: " + row["screen_id"])
        if status == "not_reviewed" and score:
            errors.append("unreviewed screen has estimate: " + row["screen_id"])
        if status in {"visual_review", "visual_gap"}:
            if (not score or not re.fullmatch(r"[a-f0-9]{40}", row["evidence_sha"])
                    or not row["evidence_url"].startswith("https://github.com/")
                    or not any(row[v] == "reviewed_first_screen" for v in ("desktop", "mobile"))):
                errors.append("visual review lacks evidence: " + row["screen_id"])
    return errors


class UiInventoryTests(unittest.TestCase):
    def setUp(self):
        self.ril = json.loads((ROOT / "docs/contracts/ril-route-guards-v1.json")
                              .read_text(encoding="utf-8"))["routes"]
        self.routes = read_tsv("routes.tsv")
        self.screens = read_tsv("screens.tsv")

    def test_viewport_manifest_covers_all_registered_screens(self):
        self.assertEqual(len(self.screens), len(manifest()))

    def test_design_review_tracks_capture_pairs_and_pins_reviewed_evidence(self):
        reviews = read_tsv("approved-design-implementation.tsv")
        self.assertCountEqual([row["screen_id"] for row in reviews],
                              [row["screen_id"] for row in manifest()])
        for row in reviews:
            with self.subTest(screen=row["screen_id"]):
                if row["visual_acceptance"] == "not_reverified":
                    self.assertFalse(row.get("evidence_sha") or row.get("artifact_url"))
                    continue
                self.assertEqual(row["visual_acceptance"], "inspected_first_viewport")
                self.assertRegex(row["evidence_sha"], r"^[0-9a-f]{40}$")
                self.assertRegex(row["artifact_url"],
                                 r"^https://github\.com/calex794/tor/actions/runs/[1-9]\d*/artifacts/[1-9]\d*$")

    def test_current_targets_are_separate_from_historical_review(self):
        targets = {r["screen_id"]: r["target_reference"]
                   for r in read_tsv("approved-design-implementation.tsv")}
        self.assertTrue(all(t and t.strip() for t in targets.values()))
        self.assertEqual(targets["GET /"], "Home V10")
        self.assertEqual(targets["GET /me/books"], "Author V5")
        self.assertEqual(targets["GET /me/books/{id}/settings/covers"], "Book properties V1")
        self.assertEqual(targets["GET /layers/{layer_id}"], "Package V2")
        for row in read_tsv("shell-contract.tsv"):
            if row["family"] == "library":
                self.assertIn("Library V11", targets[row["screen_id"]])
        for old in ("Home V9", "Library V10 / V11", "Package V1"):
            self.assertNotIn(old, targets.values())

    def test_viewport_index_requires_both_nonempty_entries_in_one_archive(self):
        row = manifest()[0]
        with TemporaryDirectory() as folder:
            left, right = (Path(folder) / name for name in ("left.zip", "right.zip"))
            with ZipFile(left, "w") as archive:
                archive.writestr(row["desktop_png"], b"desktop")
                archive.writestr(row["mobile_png"], b"")
            with ZipFile(right, "w") as archive:
                archive.writestr("shots/" + row["mobile_png"], b"mobile")
            self.assertEqual(missing_pairs([row], [left, right]), [row["screen_id"]])
            with ZipFile(right, "a") as archive:
                archive.writestr("shots/" + row["desktop_png"], b"desktop")
            self.assertEqual(missing_pairs([row], [left, right]), [])

    def test_every_registered_screen_has_an_explicit_shell_contract(self):
        rows = read_tsv("shell-contract.tsv")
        self.assertCountEqual([row["screen_id"] for row in rows],
                              [row["screen_id"] for row in self.screens])
        families = {
            "home", "public", "account", "library", "admin", "moderation",
            "auth", "confirmation", "operator", "reader", "reader-standalone", "task",
        }
        for row in rows:
            self.assertIn(row["family"], families, row["screen_id"])
            self.assertTrue(row["reason"].strip(), row["screen_id"])
            if row["family"] in {"account", "library", "admin", "task"}:
                self.assertTrue(row["parent"].startswith("/"), row["screen_id"])
        by_id = {row["screen_id"]: row for row in rows}
        self.assertEqual("library", by_id["GET /library/shared"]["family"])
        self.assertEqual("library", by_id["GET /me/library"]["family"])
        for screen in ("GET /collections", "GET /mail", "GET /mail/groups",
                       "GET /notifications", "GET /me"):
            self.assertEqual("account", by_id[screen]["family"])
        for row in rows:
            if row["screen_id"].split(" ", 1)[1].startswith("/odmen"):
                self.assertEqual("admin", row["family"])

    def test_registered_bindings_and_screen_records(self):
        self.assertEqual([], validate(self.ril, self.routes, self.screens))

    def test_new_route_cannot_silently_disappear(self):
        self.ril.append({**self.ril[0], "template": "/fixture/new-page"})
        self.assertTrue(any("coverage drift" in e for e in validate(
            self.ril, self.routes, self.screens)))

    def test_dangling_screen_is_not_accepted(self):
        row = next(r for r in self.routes if r["kind"] == "screen")
        row["screen_id"] = "GET /fixture/missing"
        self.assertTrue(any("invalid screen mapping" in e for e in validate(
            self.ril, self.routes, self.screens)))

    def test_visual_review_cannot_claim_evidence_without_sha(self):
        row = next(r for r in self.screens if r["status"] == "visual_review")
        row["evidence_sha"] = ""
        self.assertTrue(any("lacks evidence" in e for e in validate(
            self.ril, self.routes, self.screens)))


if __name__ == "__main__":
    unittest.main()
