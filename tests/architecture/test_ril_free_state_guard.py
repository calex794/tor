"""STATE-02: private current FREE progress must bind the live reader session."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from check_ril_governance import (  # noqa: E402
    _functions, _pending_free_state_guard, _private_reader_saved_state_guard, _strip_comments,
)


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


    def test_private_reader_binds_both_anchors_and_live_transport(self):
        handler = _functions(
            (ROOT / "crates/web/src/auth/private_reader.rs").read_text(encoding="utf-8")
        )["page"]
        repo = _strip_comments(
            (ROOT / "crates/reading/src/repositories/sync.rs").read_text(encoding="utf-8")
        )
        self.assertTrue(_private_reader_saved_state_guard(handler, repo))
        for before, after in (
            ("saved_state(actor, chapter_id, version_id)",
             "saved_state(chapter_id, version_id)"),
            ("free_state_for_session(actor, chapter_id, Some(&digest))",
             "free_state_for_session(1, chapter_id, Some(&digest))"),
            ("free_state_for_session(actor, chapter_id, Some(&digest))",
             "free_state_for_session(actor, chapter_id, None)"),
            ("pending_chapter_with_transport_for_session(id, Some(&digest))",
             "pending_chapter_with_transport_for_session(id, None)"),
            ("p.chapter_id == chapter_id && p.version_id == version_id",
             "p.chapter_id == chapter_id"),
        ):
            with self.subTest(before=before, after=after):
                self.assertIn(before, handler)
                self.assertFalse(_private_reader_saved_state_guard(handler.replace(before, after), repo))
        self.assertFalse(_private_reader_saved_state_guard(
            handler, repo.replace("pending_user.id=$1", "pending_user.id>0")
        ))


if __name__ == "__main__":
    unittest.main()
