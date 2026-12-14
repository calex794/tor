-- Diagnostic only; applied by the migration owner after fixture seeding.
-- Existing E1 statement triggers remain installed. Preserve their exact
-- revision behavior and record changed keys in the same transaction.
DO $guard$
BEGIN
    IF current_database() <> 'tor_ci' OR current_user <> 'tor_migrator' THEN
        RAISE EXCEPTION 'wrong disposable database or migration role';
    END IF;
END
$guard$;
BEGIN;
CREATE TABLE public.home_rank_ci_delta (
    revision bigint NOT NULL CHECK(revision>0),
    book_id bigint NOT NULL CHECK(book_id>=0),
    PRIMARY KEY(revision,book_id)
);
REVOKE ALL ON public.home_rank_ci_delta FROM PUBLIC,tor_app;
GRANT SELECT ON public.home_rank_ci_delta TO tor_app;

CREATE FUNCTION public.home_rank_ci_append(keys bigint[])
RETURNS void LANGUAGE plpgsql SET search_path=pg_catalog AS $$
DECLARE
    next_revision bigint;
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
    INSERT INTO public.home_rank_ci_delta(revision,book_id)
    SELECT next_revision,k FROM unnest(keys) AS key(k);
END $$;
REVOKE ALL ON FUNCTION public.home_rank_ci_append(bigint[]) FROM PUBLIC,tor_app;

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
    PERFORM public.home_rank_ci_append(keys);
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
    PERFORM public.home_rank_ci_append(keys);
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
    PERFORM public.home_rank_ci_append(keys);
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
    PERFORM public.home_rank_ci_append(keys);
    RETURN NULL;
END $$;

-- CREATE OR REPLACE retains the original grants; assert the actual role.
DO $grants$
BEGIN
    IF NOT has_table_privilege('tor_app','public.home_rank_ci_delta','SELECT')
       OR has_table_privilege('tor_app','public.home_rank_ci_delta','INSERT,UPDATE,DELETE,TRUNCATE,TRIGGER,REFERENCES')
       OR has_function_privilege('tor_app','public.home_rank_ci_append(bigint[])','EXECUTE')
       OR has_function_privilege('tor_app','public.home_rank_bump()','EXECUTE')
       OR has_function_privilege('tor_app','public.home_rank_books_changed()','EXECUTE')
       OR has_function_privilege('tor_app','public.home_rank_audiences_changed()','EXECUTE')
       OR has_function_privilege('tor_app','public.home_rank_campaigns_changed()','EXECUTE') THEN
        RAISE EXCEPTION 'unsafe diagnostic journal grants';
    END IF;
END
$grants$;
COMMIT;
\echo HOME_DELTA_INSTALLED
