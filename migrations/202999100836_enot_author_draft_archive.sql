-- BOOK-07: an author archive is not the platform's hard removal flag.
-- Keep the working draft and its exact bytes as a D-001 logical version.
ALTER TABLE chapters ADD COLUMN author_draft_archived_at TIMESTAMPTZ;
ALTER TABLE chapters ADD CONSTRAINT chapters_author_archive_draft_check
    CHECK (author_draft_archived_at IS NULL
        OR (visibility='draft' AND access_level='free' AND price_amount=0));
CREATE INDEX chapters_author_draft_archive_page
    ON chapters (book_id, chapter_no)
    WHERE author_draft_archived_at IS NOT NULL AND NOT is_deleted AND NOT admin_hold;
