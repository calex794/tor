-- B-12: order keys are independent of chapter_no, including reserved deleted numbers.
ALTER TABLE books
    ADD COLUMN chapter_display_order_revision BIGINT NOT NULL DEFAULT 0
        CHECK (chapter_display_order_revision >= 0);
ALTER TABLE chapters
    ADD COLUMN display_order_key BIGINT CHECK (display_order_key > 0);
CREATE UNIQUE INDEX chapters_book_display_order_key
    ON chapters (book_id, (COALESCE(display_order_key, chapter_no::BIGINT * 4294967296)));
-- Book-scoped audit is intentionally not an entitlement or chapter-version foreign key.
CREATE TABLE book_chapter_display_order_audit (
    book_id BIGINT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    revision BIGINT NOT NULL CHECK (revision > 0),
    actor_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    chapter_id BIGINT NOT NULL CHECK (chapter_id > 0),
    before_chapter_id BIGINT CHECK (before_chapter_id > 0),
    old_key BIGINT NOT NULL CHECK (old_key > 0),
    new_key BIGINT NOT NULL CHECK (new_key > 0 AND new_key <> old_key),
    moved_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (book_id, revision)
);
