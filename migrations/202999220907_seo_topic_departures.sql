-- An evicted card is no longer available to MAX(live timestamps). Keep
-- only the last departure per public facet, without book or actor IDs.
CREATE TABLE public.seo_topic_departures (
    kind text NOT NULL CHECK (kind IN ('genre','tag','fandom')),
    name text NOT NULL,
    changed_at timestamptz NOT NULL,
    PRIMARY KEY (kind,name)
);

CREATE FUNCTION public.seo_topic_departure()
RETURNS trigger LANGUAGE plpgsql
SET search_path = pg_catalog, public, pg_temp AS $$
DECLARE
    still_public boolean := false;
BEGIN
    IF TG_OP='UPDATE' THEN
        still_public := NEW.visibility='public' AND NEW.visibility_status='active'
             AND NEW.access_level='basic' AND NEW.lifecycle_status<>'pending_deletion'
             AND NOT NEW.admin_hold AND NOT NEW.is_deleted;
        IF still_public AND ROW(NEW.genres,NEW.tags,NEW.fandoms)
            IS NOT DISTINCT FROM ROW(OLD.genres,OLD.tags,OLD.fandoms) THEN
            RETURN NULL;
        END IF;
    END IF;
    INSERT INTO public.seo_topic_departures(kind,name,changed_at)
    SELECT DISTINCT t.kind,t.name,statement_timestamp()
    FROM (
        SELECT 'genre'::text AS kind,unnest(OLD.genres) AS name
        UNION ALL SELECT 'tag',unnest(OLD.tags)
        UNION ALL SELECT 'fandom',unnest(OLD.fandoms)
    ) t
    WHERE t.name IS NOT NULL AND NOT COALESCE(still_public AND CASE t.kind
        WHEN 'genre' THEN t.name=ANY(NEW.genres)
        WHEN 'tag' THEN t.name=ANY(NEW.tags)
        ELSE t.name=ANY(NEW.fandoms) END,false)
    ORDER BY t.kind,t.name
    ON CONFLICT(kind,name) DO UPDATE SET
        changed_at=GREATEST(seo_topic_departures.changed_at,EXCLUDED.changed_at);
    RETURN NULL;
END;
$$;

CREATE TRIGGER seo_topic_departure
AFTER DELETE OR UPDATE OF visibility,visibility_status,access_level,lifecycle_status,
    admin_hold,is_deleted,genres,tags,fandoms ON public.books
FOR EACH ROW WHEN (OLD.visibility='public' AND OLD.visibility_status='active'
    AND OLD.access_level='basic' AND OLD.lifecycle_status<>'pending_deletion'
    AND NOT OLD.admin_hold AND NOT OLD.is_deleted)
EXECUTE FUNCTION public.seo_topic_departure();
