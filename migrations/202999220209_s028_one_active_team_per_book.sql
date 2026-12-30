-- TEAM-01 / S028: one active Team association per Book.
-- Preserve inactive historical links and the public-credit reset triggers.
-- Fail closed on existing conflicting active links; never pick a winner
-- or delete historical associations during an automatic migration.
CREATE UNIQUE INDEX translation_team_books_one_active
    ON translation_team_books (book_id)
    WHERE is_active;
