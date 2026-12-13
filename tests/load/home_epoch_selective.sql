-- Diagnostic replacement for UPDATE triggers only.
BEGIN;
DO $$
BEGIN
    IF current_database()<>'tor_ci' OR current_user<>'tor_migrator'
       OR to_regclass('public.home_rank_probe_epoch') IS NULL THEN
        RAISE EXCEPTION 'wrong epoch fixture';
    END IF;
END $$;

DROP TRIGGER IF EXISTS home_rank_probe_books_update ON public.books;
DROP TRIGGER home_rank_probe_books ON public.books;
CREATE TRIGGER home_rank_probe_books
AFTER INSERT OR DELETE OR TRUNCATE ON public.books
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_bump();

CREATE OR REPLACE FUNCTION public.home_rank_probe_books_changed()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    -- Exact comparison of candidate membership/order inputs; all other
    -- fields remain live in hydration and never authorize from this epoch.
    IF EXISTS(
        (SELECT id,created_at,visibility,visibility_status,lifecycle_status,admin_hold,is_deleted,access_level FROM old_rank_rows
         EXCEPT SELECT id,created_at,visibility,visibility_status,lifecycle_status,admin_hold,is_deleted,access_level FROM new_rank_rows)
        UNION ALL
        (SELECT id,created_at,visibility,visibility_status,lifecycle_status,admin_hold,is_deleted,access_level FROM new_rank_rows
         EXCEPT SELECT id,created_at,visibility,visibility_status,lifecycle_status,admin_hold,is_deleted,access_level FROM old_rank_rows)
    ) THEN
        UPDATE public.home_rank_probe_epoch SET revision=revision+1 WHERE singleton;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'missing candidate generation counter';
        END IF;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_probe_books_changed() FROM PUBLIC, tor_app;
CREATE TRIGGER home_rank_probe_books_update
AFTER UPDATE ON public.books
REFERENCING OLD TABLE AS old_rank_rows NEW TABLE AS new_rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_books_changed();

DROP TRIGGER IF EXISTS home_rank_probe_audiences_update ON public.book_recommendation_audiences;
DROP TRIGGER home_rank_probe_audiences ON public.book_recommendation_audiences;
CREATE TRIGGER home_rank_probe_audiences
AFTER INSERT OR DELETE OR TRUNCATE ON public.book_recommendation_audiences
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_bump();

CREATE OR REPLACE FUNCTION public.home_rank_probe_audiences_changed()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    -- Exact comparison of candidate membership/order inputs; all other
    -- fields remain live in hydration and never authorize from this epoch.
    IF EXISTS(
        (SELECT book_id,audience FROM old_rank_rows
         EXCEPT SELECT book_id,audience FROM new_rank_rows)
        UNION ALL
        (SELECT book_id,audience FROM new_rank_rows
         EXCEPT SELECT book_id,audience FROM old_rank_rows)
    ) THEN
        UPDATE public.home_rank_probe_epoch SET revision=revision+1 WHERE singleton;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'missing candidate generation counter';
        END IF;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_probe_audiences_changed() FROM PUBLIC, tor_app;
CREATE TRIGGER home_rank_probe_audiences_update
AFTER UPDATE ON public.book_recommendation_audiences
REFERENCING OLD TABLE AS old_rank_rows NEW TABLE AS new_rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_audiences_changed();

DROP TRIGGER IF EXISTS home_rank_probe_campaigns_update ON public.editorial_campaigns;
DROP TRIGGER home_rank_probe_campaigns ON public.editorial_campaigns;
CREATE TRIGGER home_rank_probe_campaigns
AFTER INSERT OR DELETE OR TRUNCATE ON public.editorial_campaigns
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_bump();

CREATE OR REPLACE FUNCTION public.home_rank_probe_campaigns_changed()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    -- Exact comparison of candidate membership/order inputs; all other
    -- fields remain live in hydration and never authorize from this epoch.
    IF EXISTS(
        (SELECT id,book_id,slot,status,starts_at,ends_at,priority FROM old_rank_rows
         EXCEPT SELECT id,book_id,slot,status,starts_at,ends_at,priority FROM new_rank_rows)
        UNION ALL
        (SELECT id,book_id,slot,status,starts_at,ends_at,priority FROM new_rank_rows
         EXCEPT SELECT id,book_id,slot,status,starts_at,ends_at,priority FROM old_rank_rows)
    ) THEN
        UPDATE public.home_rank_probe_epoch SET revision=revision+1 WHERE singleton;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'missing candidate generation counter';
        END IF;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_probe_campaigns_changed() FROM PUBLIC, tor_app;
CREATE TRIGGER home_rank_probe_campaigns_update
AFTER UPDATE ON public.editorial_campaigns
REFERENCING OLD TABLE AS old_rank_rows NEW TABLE AS new_rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_campaigns_changed();
COMMIT;
