-- HOME-PERF-23a / E1: transactional candidate-generation revision.
-- The version is only a freshness token, never authorization. Existing
-- SQLx migrations, ACL checks, and serving queries are unchanged.
-- Install in a measured maintenance window; relevant writers share one row.
CREATE TABLE public.home_rank_epoch (
    singleton boolean PRIMARY KEY CHECK(singleton),
    revision bigint NOT NULL CHECK(revision > 0)
);
INSERT INTO public.home_rank_epoch VALUES(true, 1);
REVOKE ALL ON TABLE public.home_rank_epoch FROM PUBLIC;
CREATE FUNCTION public.home_rank_bump()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    -- UPSERT also fires INSERT statement triggers for an empty INSERT set.
    -- TRUNCATE has no transition table and invalidates conservatively.
    IF TG_OP <> 'TRUNCATE' THEN
        IF NOT EXISTS (SELECT 1 FROM rank_rows) THEN
            RETURN NULL;
        END IF;
    END IF;
    UPDATE public.home_rank_epoch
    SET revision=revision+1 WHERE singleton;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'missing candidate generation counter';
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_bump() FROM PUBLIC;

CREATE TRIGGER home_rank_books_insert
AFTER INSERT ON public.books
REFERENCING NEW TABLE AS rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();
CREATE TRIGGER home_rank_books_delete
AFTER DELETE ON public.books
REFERENCING OLD TABLE AS rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();
CREATE TRIGGER home_rank_books_truncate
AFTER TRUNCATE ON public.books
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();

CREATE FUNCTION public.home_rank_books_changed()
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
        UPDATE public.home_rank_epoch SET revision=revision+1 WHERE singleton;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'missing candidate generation counter';
        END IF;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_books_changed() FROM PUBLIC;
CREATE TRIGGER home_rank_books_update
AFTER UPDATE ON public.books
REFERENCING OLD TABLE AS old_rank_rows NEW TABLE AS new_rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_books_changed();

CREATE TRIGGER home_rank_audiences_insert
AFTER INSERT ON public.book_recommendation_audiences
REFERENCING NEW TABLE AS rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();
CREATE TRIGGER home_rank_audiences_delete
AFTER DELETE ON public.book_recommendation_audiences
REFERENCING OLD TABLE AS rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();
CREATE TRIGGER home_rank_audiences_truncate
AFTER TRUNCATE ON public.book_recommendation_audiences
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();

CREATE FUNCTION public.home_rank_audiences_changed()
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
        UPDATE public.home_rank_epoch SET revision=revision+1 WHERE singleton;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'missing candidate generation counter';
        END IF;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_audiences_changed() FROM PUBLIC;
CREATE TRIGGER home_rank_audiences_update
AFTER UPDATE ON public.book_recommendation_audiences
REFERENCING OLD TABLE AS old_rank_rows NEW TABLE AS new_rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_audiences_changed();

CREATE TRIGGER home_rank_campaigns_insert
AFTER INSERT ON public.editorial_campaigns
REFERENCING NEW TABLE AS rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();
CREATE TRIGGER home_rank_campaigns_delete
AFTER DELETE ON public.editorial_campaigns
REFERENCING OLD TABLE AS rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();
CREATE TRIGGER home_rank_campaigns_truncate
AFTER TRUNCATE ON public.editorial_campaigns
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_bump();

CREATE FUNCTION public.home_rank_campaigns_changed()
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
        UPDATE public.home_rank_epoch SET revision=revision+1 WHERE singleton;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'missing candidate generation counter';
        END IF;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_campaigns_changed() FROM PUBLIC;
CREATE TRIGGER home_rank_campaigns_update
AFTER UPDATE ON public.editorial_campaigns
REFERENCING OLD TABLE AS old_rank_rows NEW TABLE AS new_rank_rows
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_campaigns_changed();

-- Some disposable migration-smoke installations have no application role.
-- Keep mutation privileges with the migration owner and trigger functions.
DO $home_rank_grants$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        REVOKE ALL ON TABLE public.home_rank_epoch FROM tor_app;
        GRANT SELECT ON TABLE public.home_rank_epoch TO tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_bump() FROM tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_books_changed() FROM tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_audiences_changed() FROM tor_app;
        REVOKE ALL ON FUNCTION public.home_rank_campaigns_changed() FROM tor_app;
    END IF;
END
$home_rank_grants$;
