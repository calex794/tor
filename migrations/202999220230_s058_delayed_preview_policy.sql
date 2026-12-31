-- S058: public announcements of saved, waiting chapters are opt-in.
-- Constant defaults do not rewrite existing book rows or publish any chapter.
ALTER TABLE books
    ADD COLUMN delayed_preview_mode text NOT NULL DEFAULT 'hidden',
    ADD COLUMN delayed_preview_count integer NOT NULL DEFAULT 10,
    ADD COLUMN delayed_preview_show_dates boolean NOT NULL DEFAULT false,
    ADD COLUMN delayed_preview_revision bigint NOT NULL DEFAULT 0,
    ADD CONSTRAINT books_delayed_preview_mode_check
        CHECK (delayed_preview_mode IN ('hidden','next','all')),
    ADD CONSTRAINT books_delayed_preview_count_check
        CHECK (delayed_preview_count BETWEEN 1 AND 10000),
    ADD CONSTRAINT books_delayed_preview_revision_check
        CHECK (delayed_preview_revision>=0);
