"""Exhaustive synthetic profiles through the real embedded runtime validator.

No live configuration is read, and only the systemd budget query is stubbed.
The separate shell integration tests exercise real file ownership, syntax,
duplicate detection, secret redaction, and immutable input files.
"""
import contextlib
import io
from itertools import product
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
GUARD = (ROOT / "ops/go-live-postgres-vps.sh").read_text(encoding="utf-8")
PYTHON = GUARD.split("# TOR_RUNTIME_ENV_GUARD_BEGIN\n", 1)[1].split(
    "# TOR_RUNTIME_ENV_GUARD_END", 1
)[0].split("<<'PY'\n", 1)[1].split("\nPY\n", 1)[0]
DEFINITIONS = PYTHON.split("\ntry:\n    values, locations = read_env(", 1)[0]

SEO = ("TOR_SEO_MODE", "TOR_SEO_HTTP_READY",
       "TOR_CHAPTER_SEO_HTTP_READY", "TOR_CHAPTER_SEO_WORKER_ENABLED")
MAIL = ("TOR_PASSWORD_RESET_ENABLED", "TOR_PASSWORD_RESET_QUEUE_ENABLED",
        "TOR_MAIL_DISPATCH_WORKER_ENABLED")
PAID = ("TOR_PAID_GRANTS_ENABLED", "TOR_PAID_AUTHOR_PUBLISH_ENABLED",
        "TOR_PAID_AUTHOR_S3_ONLY_ENABLED")
PACK = ("TOR_DROP_PACK_WORKER_ENABLED", "TOR_DROP_PACK_PLANNER_ENABLED",
        "TOR_DROP_PACK_CUTOVER_ENABLED", "TOR_FREE_PACK_READER_ENABLED")
TARIFF = "TOR_DROP_U_SCHEDULED_TARIFF_ENABLED"
PREFIX = "TOR_GUEST_PREFIX_WORKER_ENABLED"
PILOT = "TOR_GUEST_READING_PILOT_BOOK_ID"
STATES = (None, "0", "1")
STORAGE = {
    "TOR_FREE_S3_BUCKET": "free-private-ci",
    "TOR_FREE_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
    "TOR_PAID_S3_BUCKET": "paid-private-ci",
    "TOR_PAID_S3_PUBLIC_ORIGIN": "https://storage.example.invalid",
    "TOR_CONTENT_KEK_V1": "YmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmI",
    "TOR_CHAPTER_SEO_RENDER_GENERATION": "17",
    "TOR_MAIL_QUOTA_KEY": "4f" * 32,
    "TOR_POSTBOX_PROFILE_MASTER_KEY": "bW1tbW1tbW1tbW1tbW1tbW1tbW1tbW1tbW1tbW1tbW0=",
    "TOR_POSTBOX_PROFILE_KEY_VERSION": "1",
    "TOR_MAIL_OPERATOR_TEST_RECIPIENT": "private-ci@example.invalid",
}


def profile(names, values, extra=None):
    return {**STORAGE, **(extra or {}),
            **{name: value for name, value in zip(names, values) if value is not None}}


def signature(values):
    """Independent expected effective behavior of the supported startup profiles."""
    on = lambda name: values.get(name) == "1"
    tariff = on(TARIFF)
    mode = values.get(SEO[0], "disabled")
    named = {
        "prepare-chapters": (True, False, False, True),
        "public-books": (True, True, False, tariff),
        "public-books-prepare": (True, True, False, True),
        "public-chapters": (True, True, True, True),
    }
    seo = named.get(mode)
    if seo is None:
        public = mode == "public"
        books = public and on(SEO[1])
        seo = (public, books, books and on(SEO[2]),
               values.get(SEO[3], "1" if tariff else "0") == "1")
    mail = (on(MAIL[2]) if MAIL[0] not in values and MAIL[1] not in values
            else on(MAIL[0]) and on(MAIL[1]))
    grants = on(PAID[0])
    modern = (on(PAID[2]) if PAID[2] in values
              else grants and PAID[1] not in values)
    writer = on(PAID[1]) if PAID[1] in values else modern
    paid = (grants, writer, modern)
    pack = (values.get(PACK[0], "1" if on(PACK[1]) or on(PACK[2]) else "0") == "1",
            on(PACK[1]), on(PACK[2]), on(PACK[3]))
    # For omitted guest prefix, the existing automatic selection is on
    # in this authenticated, schema-ready, FREE-provider fixture.
    prefix = (values.get(PREFIX, "1") == "1", on(PREFIX) or tariff)
    return seo, mail, on(MAIL[2]), paid, pack, prefix, tariff, values.get(PILOT, "0")


class CanonicalProfileMatrixTests(unittest.TestCase):
    def setUp(self):
        self.guard = {}
        # Compile only the existing trusted repository's declarations, not
        # its command-line entrypoint. No /etc paths or subprocess are used.
        exec(compile(DEFINITIONS, "embedded-runtime-guard", "exec"), self.guard)
        self.guard["mail_stop_budget_ok"] = lambda: True
        self.checked = 0

    def locations(self, values):
        return {name: ("tor-runtime.env", i + 1) for i, name in enumerate(values)}

    def valid(self, values):
        self.guard["problems"].clear()
        self.guard["validate"](values, self.locations(values))
        return not self.guard["problems"]

    def plan(self, values):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            accepted = self.guard["canonical_plan"](values, self.locations(values))
        return accepted, output.getvalue().splitlines()

    def verify(self, values):
        if not self.valid(values):
            return
        before = dict(values)
        accepted, lines = self.plan(values)
        self.assertEqual(values, before)
        self.assertFalse(self.guard["problems"])
        candidate = dict(values)
        blocked = False
        for line in lines:
            fields = dict(part.split("=", 1) for part in line.split()[1:] if "=" in part)
            if line.startswith("TOR_RUNTIME_CANONICAL_REMOVE "):
                del candidate[fields["parameter"]]
            elif line.startswith("TOR_RUNTIME_CANONICAL_REPLACE "):
                candidate[fields["parameter"]] = fields["value"]
            elif line.startswith("TOR_RUNTIME_CANONICAL_BLOCK "):
                self.assertEqual(fields["reason"], "legacy-paid-write-path-needs-storage-acceptance")
                blocked = True
        self.assertTrue(self.valid(candidate))
        self.assertEqual(signature(values), signature(candidate))
        self.assertEqual(accepted, candidate == values and not blocked)
        canonical, again = self.plan(candidate)
        self.assertEqual(canonical, not blocked)
        self.assertFalse(any(line.startswith(("TOR_RUNTIME_CANONICAL_REMOVE ",
                                             "TOR_RUNTIME_CANONICAL_REPLACE "))
                             for line in again))
        self.checked += 1

    def test_all_legacy_and_named_seo_modes_with_and_without_tariff(self):
        for tariff in (False, True):
            extra = {}
            if tariff:
                extra = {TARIFF: "1", PAID[0]: "1", PAID[2]: "1",
                         "TOR_DROP_U_SELECTED_READER_ENABLED": "1", PACK[3]: "1"}
            for mode, book, chapter, worker in product(
                (None, "disabled", "pilot", "public", "prepare-chapters",
                 "public-books", "public-books-prepare", "public-chapters"),
                STATES, STATES, STATES,
            ):
                self.verify(profile(SEO, (mode, book, chapter, worker),
                                    {PACK[3]: "1", **extra}))
        self.assertGreater(self.checked, 50)
        print(f"TOR_CANONICAL_SEO_MATRIX_OK accepted={self.checked}")

    def test_mail_paid_pack_and_pilot_combinations(self):
        for selectors in (MAIL, PAID, PACK):
            for values in product(STATES, repeat=len(selectors)):
                self.verify(profile(selectors, values))
        for pilot, prefix in product(("0", "7"), STATES):
            self.verify(profile(
                (PILOT, PREFIX), (pilot, prefix),
                {TARIFF: "1", PAID[0]: "1", PAID[2]: "1",
                 "TOR_DROP_U_SELECTED_READER_ENABLED": "1", PACK[3]: "1",
                 SEO[0]: "public-chapters"},
            ))
        self.assertGreater(self.checked, 50)
        print(f"TOR_CANONICAL_DEPENDENCY_MATRIX_OK accepted={self.checked}")

    def test_seo_standalone_prewarm_intent_survives_later_tariff_stop(self):
        for book, worker in product(("0", "1"), (None, "1")):
            values = profile(SEO, ("public", book, "0", worker),
                             {TARIFF: "1", PAID[0]: "1", PAID[2]: "1",
                              "TOR_DROP_U_SELECTED_READER_ENABLED": "1", PACK[3]: "1"})
            self.assertTrue(self.valid(values))
            _, lines = self.plan(values)
            candidate = dict(values)
            for line in lines:
                fields = dict(part.split("=", 1) for part in line.split()[1:] if "=" in part)
                if line.startswith("TOR_RUNTIME_CANONICAL_REMOVE "):
                    del candidate[fields["parameter"]]
                elif line.startswith("TOR_RUNTIME_CANONICAL_REPLACE "):
                    candidate[fields["parameter"]] = fields["value"]
            for settings in (values, candidate):
                settings[TARIFF] = "0"
                self.assertTrue(self.valid(settings))
            self.assertEqual(signature(values), signature(candidate))

    def test_candidate_revalidation_failure_suppresses_all_edit_advice(self):
        values = profile(MAIL, ("1", "1", "1"))
        self.assertTrue(self.valid(values))
        # Simulate the read-only stop budget becoming unavailable after the
        # original check. No actionable plan should be emitted.
        self.guard["mail_stop_budget_ok"] = lambda: False
        accepted, lines = self.plan(values)
        self.assertFalse(accepted)
        self.assertEqual(lines, ["TOR_RUNTIME_CANONICAL_BLOCK reason=candidate-validation-failed"])


if __name__ == "__main__":
    unittest.main()
