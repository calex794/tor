-- HOME-PERF-03 / R3: additive B-owned ordered first-release facts.
-- This is not a cache of book access, publication state or a final shelf.
-- SQLx runs the entire migration transactionally. Serialize source writes
-- during backfill and index creation; deploy only in a measured maintenance
-- window. No existing migration, release event or publication is rewritten.
LOCK TABLE public.chapters IN SHARE ROW EXCLUSIVE MODE;
LOCK TABLE public.chapter_first_release_events IN SHARE ROW EXCLUSIVE MODE;

-- The composite unique index makes book identity a real FK, not a copied
-- unchecked attribute. PostgreSQL maintains it on any chapter reassignment.
CREATE UNIQUE INDEX home_release_chapter_identity_idx
    ON public.chapters(id,book_id);

CREATE TABLE public.home_release_facts (
    chapter_id bigint PRIMARY KEY,
    book_id bigint NOT NULL,
    released_at timestamptz NOT NULL,
    CONSTRAINT home_release_fact_source_fk FOREIGN KEY(chapter_id)
        REFERENCES public.chapter_first_release_events(chapter_id)
        ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT home_release_fact_chapter_fk FOREIGN KEY(chapter_id,book_id)
        REFERENCES public.chapters(id,book_id)
        ON UPDATE CASCADE ON DELETE CASCADE
);

CREATE INDEX home_release_facts_order_idx ON public.home_release_facts
    (released_at DESC,book_id DESC,chapter_id DESC);

CREATE FUNCTION public.sync_home_release_fact()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER
SET search_path=pg_catalog AS $$
BEGIN
    IF TG_OP='UPDATE' AND NEW.chapter_id IS DISTINCT FROM OLD.chapter_id THEN
        DELETE FROM public.home_release_facts WHERE chapter_id=OLD.chapter_id;
    END IF;
    INSERT INTO public.home_release_facts(chapter_id,book_id,released_at)
    SELECT NEW.chapter_id,c.book_id,NEW.created_at
    FROM public.chapters c WHERE c.id=NEW.chapter_id
    ON CONFLICT(chapter_id) DO UPDATE
    SET book_id=excluded.book_id,released_at=excluded.released_at;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.sync_home_release_fact() FROM PUBLIC;

CREATE TRIGGER home_release_fact_sync
AFTER INSERT OR UPDATE OF chapter_id,created_at ON public.chapter_first_release_events
FOR EACH ROW EXECUTE FUNCTION public.sync_home_release_fact();

INSERT INTO public.home_release_facts(chapter_id,book_id,released_at)
SELECT e.chapter_id,c.book_id,e.created_at
FROM public.chapter_first_release_events e JOIN public.chapters c ON c.id=e.chapter_id;

-- Fail the migration rather than publish an incomplete initial projection.
DO $$
BEGIN
    IF EXISTS (
        (SELECT e.chapter_id,c.book_id,e.created_at
         FROM public.chapter_first_release_events e JOIN public.chapters c ON c.id=e.chapter_id
         EXCEPT SELECT chapter_id,book_id,released_at FROM public.home_release_facts)
        UNION ALL
        (SELECT chapter_id,book_id,released_at FROM public.home_release_facts
         EXCEPT SELECT e.chapter_id,c.book_id,e.created_at
         FROM public.chapter_first_release_events e JOIN public.chapters c ON c.id=e.chapter_id)
    ) THEN
        RAISE EXCEPTION 'incomplete ordered first-release projection';
    END IF;
END $$;

-- Existing installation default table grants include application writes.
-- The projection is maintained by the migration-owned trigger and FKs.
REVOKE ALL ON TABLE public.home_release_facts FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        REVOKE ALL ON FUNCTION public.sync_home_release_fact() FROM tor_app;
        REVOKE ALL ON TABLE public.home_release_facts FROM tor_app;
        GRANT SELECT ON TABLE public.home_release_facts TO tor_app;
    END IF;
END $$;
ANALYZE public.home_release_facts;
