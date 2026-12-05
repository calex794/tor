-- B-12: order keys are independent of chapter_no, including reserved deleted numbers.
ALTER TABLE books
    ADD COLUMN chapter_display_order_revision BIGINT NOT NULL DEFAULT 0
        CHECK (chapter_display_order_revision >= 0);
ALTER TABLE chapters
    ADD COLUMN display_order_key BIGINT CHECK (display_order_key > 0);
CREATE UNIQUE INDEX chapters_book_display_order_key
    ON chapters (book_id, (COALESCE(display_order_key, chapter_no::BIGINT * 4294967296)));
