-- Reuse the same durable projection checkpoint; topic identities are textual.
ALTER TABLE public.seo_indexnow_checkpoint
    ADD COLUMN topic_kind text NOT NULL DEFAULT 'genre'
        CHECK (topic_kind IN ('genre','tag','fandom')),
    ADD COLUMN after_path text NOT NULL DEFAULT ''
        CHECK (octet_length(after_path)<=2416);
CREATE INDEX seo_indexnow_topic_history
    ON public.seo_indexnow_urls ((path COLLATE "C"))
    WHERE path LIKE '/catalog?%';
