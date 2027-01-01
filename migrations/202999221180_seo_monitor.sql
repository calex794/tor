-- S060. One resumable pass and two completed summaries. No URL, source,
-- reader, book or chapter history. Watermarks are scheduling hints only.
CREATE TABLE public.seo_monitor (
    slot integer PRIMARY KEY CHECK (slot BETWEEN 0 AND 2),
    generation bigint NOT NULL,
    revision bigint NOT NULL,
    started_at timestamptz NOT NULL,
    observed_at timestamptz NOT NULL,
    chapter_cursor bigint NOT NULL DEFAULT 0,
    chapter_end bigint NOT NULL DEFAULT 0,
    book_cursor bigint NOT NULL DEFAULT 0,
    book_end bigint NOT NULL DEFAULT 0,
    books bigint NOT NULL DEFAULT 0,
    book_candidates bigint NOT NULL DEFAULT 0,
    published bigint NOT NULL DEFAULT 0,
    free bigint NOT NULL DEFAULT 0,
    guest_full bigint NOT NULL DEFAULT 0,
    eligible bigint NOT NULL DEFAULT 0,
    verified bigint NOT NULL DEFAULT 0,
    CHECK (books >= book_candidates AND book_candidates >= 0),
    CHECK (published >= free AND free >= guest_full AND guest_full >= eligible
           AND eligible >= verified AND verified >= 0)
);
