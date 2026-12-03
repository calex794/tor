"""ENOT-00: every registered RIL binding must have a visual inventory disposition."""
import csv
import json
import re
import unittest
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INVENTORY = ROOT / "docs/ui/inventory"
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
