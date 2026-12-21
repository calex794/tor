"""Focused fixtures for the read-only CSS parser."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
from ui_css_audit import audit_sources, new_collisions


class CssAuditTests(unittest.TestCase):
    def kinds(self, *sources):
        return [f.kind for f in audit_sources(sources)]

    def test_bad_declaration_is_not_a_pass(self):
        self.assertIn("syntax", self.kinds(("x.css", ".a { broken; }")))

    def test_identical_property_in_one_block(self):
        self.assertEqual(["duplicate-declaration"], self.kinds(
            ("x.css", ".a { color: red; color: red; }")
        ))

    def test_duplicate_block_crosses_bundle_members(self):
        kinds = self.kinds(("a.css", ".a { color:red }"),
                           ("b.css", ".a { color:red }"))
        self.assertIn("repeated-property", kinds)
        self.assertIn("repeated-block", kinds)

    def test_real_override_is_not_called_duplicate(self):
        self.assertEqual(["override"], self.kinds(
            ("a.css", ".a { color:red }"), ("b.css", ".a { color:blue }")
        ))

    def test_only_allow_existing_collisions_up_to_the_recorded_count(self):
        baseline = ["override x.css .a:hover / color: x.css"]
        css = ".a:hover { color:red } .a:hover { color:blue }"
        moved = audit_sources([("x.css", "\n" + css)])
        self.assertFalse(new_collisions(moved, baseline))
        self.assertFalse(new_collisions([], baseline))
        additional = audit_sources([("x.css", css + ".a:hover { color:green }")])
        self.assertEqual(new_collisions(additional, baseline), {baseline[0]: 1})
        for name, source in [("y.css", css), ("x.css", css.replace("color", "background")),
                             ("x.css", css.replace(".a", ".b")), ("x.css", css.replace("blue", "red"))]:
            self.assertTrue(new_collisions(audit_sources([(name, source)]), baseline))

    def test_contexts_are_independent(self):
        self.assertEqual([], self.kinds(("x.css", """
            .a { color:red }
            @media (max-width: 760px) { .a { color:blue } }
            @supports (display:grid) { .a { color:green } }
            .a { color:orange !important }
        """)))

    def test_comments_strings_functions_and_custom_properties(self):
        self.assertEqual([], self.kinds(("x.css", '''
            /* .a { color:red; color:red; } */
            .a:is(.x,.y) { content:"x;{}"; --Color:red; --color:blue; }
            @font-face { font-family:one; src:url(one.woff2); }
            @font-face { font-family:two; src:url(two.woff2); }
        ''')))

    def test_selector_group_and_media_conflicts(self):
        self.assertEqual(["override"], self.kinds(("x.css", """
            @media (max-width: 760px) {
                .a, .b { color:red }
                .b { color:blue }
            }
        """)))

    def test_nested_token_errors(self):
        self.assertIn("syntax", self.kinds(("x.css", ".a { color: [)] }")))


if __name__ == "__main__":
    unittest.main()
