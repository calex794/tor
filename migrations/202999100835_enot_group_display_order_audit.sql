-- One display revision may now include a bounded group of chapter moves.
ALTER TABLE book_chapter_display_order_audit
    DROP CONSTRAINT book_chapter_display_order_audit_pkey,
    ADD PRIMARY KEY (book_id, revision, chapter_id),
    ADD COLUMN undo_of_revision BIGINT
        CHECK (undo_of_revision > 0 AND undo_of_revision < revision);
