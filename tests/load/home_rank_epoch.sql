-- Diagnostic only; not a migration. Installed after exact fixture guard.
BEGIN;
DO $$
BEGIN
    IF current_database() <> 'tor_ci' OR current_user <> 'tor_migrator' THEN
        RAISE EXCEPTION 'wrong disposable database or owner';
    END IF;
END $$;
CREATE TABLE public.home_rank_probe_epoch (
    singleton boolean PRIMARY KEY CHECK(singleton),
    revision bigint NOT NULL CHECK(revision > 0)
);
INSERT INTO public.home_rank_probe_epoch VALUES(true, 1);
REVOKE ALL ON public.home_rank_probe_epoch FROM PUBLIC, tor_app;
GRANT SELECT ON public.home_rank_probe_epoch TO tor_app;
CREATE FUNCTION public.home_rank_probe_bump()
RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog AS $$
BEGIN
    UPDATE public.home_rank_probe_epoch
    SET revision=revision+1 WHERE singleton;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'missing candidate generation counter';
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION public.home_rank_probe_bump() FROM PUBLIC, tor_app;
CREATE TRIGGER home_rank_probe_books
AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON public.books
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_bump();
CREATE TRIGGER home_rank_probe_audiences
AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON public.book_recommendation_audiences
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_bump();
CREATE TRIGGER home_rank_probe_campaigns
AFTER INSERT OR UPDATE OR DELETE OR TRUNCATE ON public.editorial_campaigns
FOR EACH STATEMENT EXECUTE FUNCTION public.home_rank_probe_bump();
COMMIT;
