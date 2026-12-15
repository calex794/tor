-- HOME-PERF-43: exact bounded change journal for the opt-in home rank.
-- SQLx runs the migration transactionally. Prevent source commits between
-- recording the initial watermark and replacing the E1 trigger functions.
-- Requires a separately approved maintenance window; not a deployment step.
LOCK TABLE public.books, public.book_recommendation_audiences,
    public.editorial_campaigns IN SHARE ROW EXCLUSIVE MODE;
CREATE TABLE public.home_rank_delta (
    revision bigint NOT NULL CHECK(revision>0),
    book_id bigint NOT NULL CHECK(book_id>=0),
    PRIMARY KEY(revision,book_id)
);
REVOKE ALL ON public.home_rank_delta FROM PUBLIC;

-- A revision window, not a time-based retention promise. All revisions
-- strictly greater than floor_revision through the current epoch are kept.
-- Retain 64 revision increments; at most 64*1024 logically live journal rows.
CREATE TABLE public.home_rank_retention (
    singleton boolean PRIMARY KEY CHECK(singleton),
    floor_revision bigint NOT NULL CHECK(floor_revision>0)
);
INSERT INTO public.home_rank_retention
SELECT true,revision FROM public.home_rank_epoch WHERE singleton;
REVOKE ALL ON public.home_rank_retention FROM PUBLIC;

CREATE FUNCTION public.home_rank_append(keys bigint[])
RETURNS void LANGUAGE plpgsql SET search_path=pg_catalog AS $$
DECLARE
    next_revision bigint;
    old_floor bigint;
    new_floor bigint;
BEGIN
    IF cardinality(keys)=0 THEN
        RETURN;
    END IF;
    UPDATE public.home_rank_epoch
    SET revision=revision+1 WHERE singleton
    RETURNING revision INTO next_revision;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'missing candidate generation counter';
    END IF;
    -- One marker invalidates the incremental path for a large statement or
    -- TRUNCATE. Do not write one journal row for every imported Book.
    IF cardinality(keys)>1024 THEN
        keys:=ARRAY[0::bigint];
    END IF;
    INSERT INTO public.home_rank_delta(revision,book_id)
    SELECT next_revision,k FROM unnest(keys) AS key(k);
    -- Same epoch row lock serializes append/prune. One transaction publishes
    -- the data, new revision, journal and low watermark, or none of them.
    SELECT floor_revision INTO STRICT old_floor
    FROM public.home_rank_retention WHERE singleton FOR UPDATE;
    new_floor:=greatest(old_floor,next_revision-64);
    IF new_floor>old_floor THEN
        DELETE FROM public.home_rank_delta WHERE revision<=new_floor;
        UPDATE public.home_rank_retention SET floor_revision=new_floor WHERE singleton;
    END IF;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_append(bigint[]) FROM PUBLIC;

CREATE OR REPLACE FUNCTION public.home_rank_bump()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
DECLARE
    keys bigint[];
BEGIN
    IF TG_OP='TRUNCATE' THEN
        keys:=ARRAY[0::bigint];
    ELSIF TG_TABLE_NAME='books' THEN
        keys:=ARRAY(SELECT DISTINCT id FROM rank_rows ORDER BY id LIMIT 1025);
    ELSE
        keys:=ARRAY(SELECT DISTINCT book_id FROM rank_rows ORDER BY book_id LIMIT 1025);
    END IF;
    PERFORM public.home_rank_append(keys);
    RETURN NULL;
END $$;

CREATE OR REPLACE FUNCTION public.home_rank_books_changed()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
DECLARE
    keys bigint[];
BEGIN
    keys:=ARRAY(
        SELECT DISTINCT changed.id FROM (
            (SELECT id,created_at,visibility,visibility_status,lifecycle_status,admin_hold,is_deleted,access_level FROM old_rank_rows
         EXCEPT SELECT id,created_at,visibility,visibility_status,lifecycle_status,admin_hold,is_deleted,access_level FROM new_rank_rows)
        UNION ALL
        (SELECT id,created_at,visibility,visibility_status,lifecycle_status,admin_hold,is_deleted,access_level FROM new_rank_rows
         EXCEPT SELECT id,created_at,visibility,visibility_status,lifecycle_status,admin_hold,is_deleted,access_level FROM old_rank_rows)
        ) changed
        ORDER BY changed.id LIMIT 1025
    );
    PERFORM public.home_rank_append(keys);
    RETURN NULL;
END $$;

CREATE OR REPLACE FUNCTION public.home_rank_audiences_changed()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
DECLARE
    keys bigint[];
BEGIN
    keys:=ARRAY(
        SELECT DISTINCT changed.book_id FROM (
            (SELECT book_id,audience FROM old_rank_rows
         EXCEPT SELECT book_id,audience FROM new_rank_rows)
        UNION ALL
        (SELECT book_id,audience FROM new_rank_rows
         EXCEPT SELECT book_id,audience FROM old_rank_rows)
        ) changed
        ORDER BY changed.book_id LIMIT 1025
    );
    PERFORM public.home_rank_append(keys);
    RETURN NULL;
END $$;

CREATE OR REPLACE FUNCTION public.home_rank_campaigns_changed()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
DECLARE
    keys bigint[];
BEGIN
    keys:=ARRAY(
        SELECT DISTINCT changed.book_id FROM (
            (SELECT id,book_id,slot,status,starts_at,ends_at,priority FROM old_rank_rows
         EXCEPT SELECT id,book_id,slot,status,starts_at,ends_at,priority FROM new_rank_rows)
        UNION ALL
        (SELECT id,book_id,slot,status,starts_at,ends_at,priority FROM new_rank_rows
         EXCEPT SELECT id,book_id,slot,status,starts_at,ends_at,priority FROM old_rank_rows)
        ) changed
        ORDER BY changed.book_id LIMIT 1025
    );
    PERFORM public.home_rank_append(keys);
    RETURN NULL;
END $$;


-- Match E1 on fresh installations without an application role.
DO $home_rank_delta_grants$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        REVOKE ALL ON TABLE public.home_rank_delta FROM tor_app;
        REVOKE ALL ON TABLE public.home_rank_retention FROM tor_app;
        GRANT SELECT ON TABLE public.home_rank_delta TO tor_app;
        GRANT SELECT ON TABLE public.home_rank_retention TO tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_append(bigint[]) FROM tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_bump() FROM tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_books_changed() FROM tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_audiences_changed() FROM tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_campaigns_changed() FROM tor_app;
    END IF;
END
$home_rank_delta_grants$;
