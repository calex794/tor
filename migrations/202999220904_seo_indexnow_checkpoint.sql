-- S060 / F-13. Durable baseline and repair sweep. No external I/O.
-- One cursor per projection family; capture a fixed high-water per pass.
-- A separate bounded known-history index also finds physically deleted IDs.
ALTER TABLE public.seo_indexnow_urls ADD COLUMN numeric_id bigint
    GENERATED ALWAYS AS (
        CASE WHEN path LIKE '/reader/%' OR path LIKE '/books/%'
             THEN split_part(path,'/',3)::bigint END
    ) STORED;
ALTER TABLE public.seo_indexnow_urls ADD CONSTRAINT seo_indexnow_numeric_range
    CHECK (numeric_id IS NULL OR numeric_id BETWEEN 1 AND 100000000);
CREATE INDEX seo_indexnow_chapter_history ON public.seo_indexnow_urls(numeric_id)
    WHERE path LIKE '/reader/%';
CREATE TABLE public.seo_indexnow_checkpoint (
    family text PRIMARY KEY CHECK (family IN ('chapter','book','topic')),
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    after_id bigint NOT NULL DEFAULT 0 CHECK (after_id>=0),
    through_id bigint NOT NULL DEFAULT 0 CHECK (through_id BETWEEN after_id AND 100000000),
    completed_passes bigint NOT NULL DEFAULT 0 CHECK (completed_passes>=0)
);
