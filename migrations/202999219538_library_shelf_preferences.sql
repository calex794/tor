-- READER-LIBRARY-V10: manual labels on existing private bookmarks.
-- NULL deliberately preserves the absence of an explicit reader choice.
-- Neither field is a completion, public like, follow, purchase or access grant.
ALTER TABLE public.reader_library_items
    ADD COLUMN reading_state TEXT
        CHECK (reading_state IN ('reading', 'planned', 'read', 'paused', 'dropped')),
    ADD COLUMN favorite BOOLEAN NOT NULL DEFAULT FALSE;
