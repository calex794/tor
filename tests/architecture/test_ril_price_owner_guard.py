"""STATE-02: pricing is not general pending-deletion editing authority."""
from pathlib import Path
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
from check_ril_governance import _chapter_price_owner_guard, _strip_comments  # noqa: E402


class ChapterPriceOwnerGuardTests(unittest.TestCase):
    def test_exact_guard_and_fail_closed_mutations(self):
        path = ROOT / "crates/books/src/repositories/postgres/chapter_price_defaults.rs"
        source = _strip_comments(path.read_text(encoding="utf-8"))
        self.assertTrue(_chapter_price_owner_guard(source))
        mutations = (
            ("lock_owner_for_preferences(tx, actor, book, false)", "lock_owner_for_preferences(tx, actor, book, true)"),
            ("lock_book_price_owner(&mut tx, actor, book).await?", "unchecked_owner(&mut tx, actor, book).await?"),
            ("AND b.owner_user_id=$2", "AND true"),
            ("NOT b.is_deleted AND NOT b.admin_hold", "true"),
            ("b.visibility_status<>'blocked'", "true"),
            ("OR ($3 AND (b.lifecycle_status='pending_deletion'", "OR (true AND (b.lifecycle_status='pending_deletion'"),
            ("tor_book_direct_current_eligible(", "unchecked_pending_eligible("),
            ("FOR UPDATE OF b", "FOR SHARE OF b"),
            ("role='owner' AND is_active FOR SHARE", "role='editor' FOR SHARE"),
        )
        for before, after in mutations:
            with self.subTest(before=before):
                self.assertIn(before, source)
                self.assertFalse(_chapter_price_owner_guard(source.replace(before, after)))


if __name__ == "__main__":
    unittest.main()
