-- S058: author temporarily withdraws a previously published edition.
-- Constant default is metadata-only on supported PostgreSQL. No existing
-- chapters, publication pointers, purchase pins or timestamps are rewritten.
ALTER TABLE chapters
    ADD COLUMN author_republication_pending boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT chapters_republication_is_private
        CHECK (NOT author_republication_pending OR visibility <> 'public');
