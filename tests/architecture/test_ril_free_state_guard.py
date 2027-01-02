"""STATE-02: private current FREE progress must bind the live reader session."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from check_ril_governance import _functions, _pending_free_state_guard, _strip_comments  # noqa: E402


class FreeStateGuardTests(unittest.TestCase):
    def test_exact_session_bound_read_and_fail_closed_mutations(self):
        handler = _functions(
            (ROOT / "crates/web/src/auth/sync_actions.rs").read_text(encoding="utf-8")
        )["get_free"]
        repo = _strip_comments(
            (ROOT / "crates/reading/src/repositories/sync.rs").read_text(encoding="utf-8")
        )
        self.assertTrue(_pending_free_state_guard(handler, repo))
        for before, after in (
            ("free_state_for_session(actor, chapter_id, Some(&digest))",
             "free_state_for_session(actor, chapter_id, None)"),
            ("free_state_for_session(actor, chapter_id, Some(&digest))",
             "free_state_for_session(1, chapter_id, Some(&digest))"),
            ("session_token_digest(&token)", "session_token_digest(\"other\")"),
        ):
            with self.subTest(handler=before):
                self.assertIn(before, handler)
                self.assertFalse(_pending_free_state_guard(handler.replace(before, after), repo))
        for before, after in (
            ("pending_user.id=$1", "pending_user.id>0"),
            ("pending_session.revoked_at IS NULL", "true"),
            ("pending_session.expires_at>now()", "true"),
            ("tor_book_direct_current_eligible(", "unverified_pending_eligible("),
            ("NOT book.admin_hold AND NOT book.is_deleted", "true"),
        ):
            with self.subTest(repo=before):
                self.assertIn(before, repo)
                self.assertFalse(_pending_free_state_guard(handler, repo.replace(before, after)))


if __name__ == "__main__":
    unittest.main()
