"""SEO-01: private robots directives are not blanket edge overrides."""
from pathlib import Path
import json
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from audit_seo_edge import check_candidate, review


class SeoEdgeHeaderPolicy(unittest.TestCase):
    def test_candidate_retains_only_internal_error_document_headers(self):
        report = check_candidate(ROOT)
        self.assertEqual(report["result"], "NO_UNREVIEWED_OVERRIDE_FOUND")
        self.assertEqual(report["fallback_documents"], 2)

    def test_unscoped_header_in_any_context_requires_review(self):
        header = 'add_header X-Robots-Tag "noindex, nofollow" always;'
        for config in (
            header,
            "http { " + header + " }",
            "server { " + header + " }",
            "server { location / { " + header + " } }",
            "server { location = /books/42 { " + header + " } }",
            'add_header x-robots-tag "$policy" always;',
            'add_header X-Robots-Tag "index,follow" always;',
        ):
            with self.subTest(config=config):
                report = review(config)
                self.assertEqual(report["result"], "REVIEW_REQUIRED")
                self.assertIn("ROBOTS_OVERRIDE_REQUIRES_SCOPE_REVIEW", report["findings"])

    def test_exact_fallback_exception_requires_internal_scope(self):
        prefix = 'location = /_fallback/index.html { '
        header = 'add_header X-Robots-Tag "noindex, nofollow" always; }'
        self.assertEqual(review(prefix + "internal; " + header)["fallback_documents"], 1)
        self.assertEqual(review(prefix + header)["result"], "REVIEW_REQUIRED")
        self.assertEqual(review('location /_fallback/ { internal; ' + header)["result"],
                         "REVIEW_REQUIRED")
        self.assertEqual(review(prefix + 'internal; add_header X-Robots-Tag "index,follow" always; }')
                         ["result"], "REVIEW_REQUIRED")

    def test_upstream_header_removal_and_filter_are_not_accepted(self):
        for config in (
            'proxy_hide_header X-Robots-Tag;',
            'more_clear_headers "X-Robots-*";',
            'more_set_headers "X-Robots-Tag: noindex";',
            'more_set_headers "$dynamic";',
        ):
            with self.subTest(config=config):
                self.assertEqual(review(config)["result"], "REVIEW_REQUIRED")

    def test_comments_quotes_and_malformed_input_fail_safely(self):
        secret = "PRIVATE_FIXTURE_SECRET"
        config = ('# add_header X-Robots-Tag noindex;\n'
                  'set $example "add_header X-Robots-Tag ' + secret + '";')
        self.assertEqual(review(config)["result"], "NO_UNREVIEWED_OVERRIDE_FOUND")
        report = review('add_header X-Robots-Tag "' + secret + '";')
        self.assertNotIn(secret, json.dumps(report))
        self.assertEqual(review("server {")["result"], "NOT_VERIFIED")


if __name__ == "__main__":
    unittest.main()
