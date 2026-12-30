-- F-12 / S046. Empty policy = no authorization. No backfill or default retention.
-- Nullable columns use the existing bounded page and receipt journals.
ALTER TABLE public.flow_engine_pages
    ADD COLUMN reach_binding bytea CHECK (octet_length(reach_binding)=32);
ALTER TABLE public.flow_engine_receipts
    ADD COLUMN reach_claim bytea CHECK (reach_claim IS NULL OR (octet_length(reach_claim)=15 AND NOT applied));

CREATE FUNCTION public.flow_reach_binding_guard() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.reach_binding IS DISTINCT FROM OLD.reach_binding
       AND NEW.reach_binding IS NOT NULL THEN
        RAISE EXCEPTION 'immutable page binding' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER flow_reach_binding_immutable BEFORE UPDATE OF reach_binding ON public.flow_engine_pages
    FOR EACH ROW EXECUTE FUNCTION public.flow_reach_binding_guard();

CREATE FUNCTION public.flow_reach_claim_guard() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.reach_claim IS DISTINCT FROM OLD.reach_claim
       AND NOT (NEW.applied AND NOT OLD.applied AND NEW.reach_claim IS NULL) THEN
        RAISE EXCEPTION 'immutable admission' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER flow_reach_claim_immutable BEFORE UPDATE OF reach_claim ON public.flow_engine_receipts
    FOR EACH ROW EXECUTE FUNCTION public.flow_reach_claim_guard();

-- Only the operator can supply the reviewed retention, floor, disclosure and
-- capacity limits. Account deletion invalidates the entire prior generation,
-- including the partial UTC day. No per-account reverse index is retained.
CREATE TABLE public.flow_reach_policy (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    enabled boolean NOT NULL DEFAULT false,
    keep_days integer NOT NULL CHECK (keep_days BETWEEN 1 AND 90),
    min_accounts integer NOT NULL CHECK (min_accounts>=2),
    max_bytes bigint NOT NULL CHECK (max_bytes>0),
    valid_from_ms bigint NOT NULL CHECK (valid_from_ms>=0 AND valid_from_ms%86400000=0),
    invalidate_on_delete boolean NOT NULL CHECK (invalidate_on_delete)
);
-- Bootstrap can re-apply broad DML grants. Keep the application role
-- read-only even after such a grant. Only the owner writes the policy.
ALTER TABLE public.flow_reach_policy ENABLE ROW LEVEL SECURITY;
CREATE POLICY flow_reach_read_policy ON public.flow_reach_policy FOR SELECT USING (true);
CREATE TABLE public.flow_reach_coverage (
    day_ms bigint NOT NULL CHECK(day_ms>=0 AND day_ms%86400000=0),
    scope bigint NOT NULL CHECK(scope>=0),
    domain bigint NOT NULL CHECK(domain>0),
    covered_views bigint NOT NULL CHECK(covered_views>0),
    updated_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(day_ms,scope,domain)
);
CREATE INDEX flow_reach_scope_day ON public.flow_reach_coverage(scope,day_ms);
CREATE TABLE public.flow_reach_sketch (
    day_ms bigint NOT NULL,
    scope bigint NOT NULL,
    domain bigint NOT NULL,
    bytes bytea NOT NULL CHECK(octet_length(bytes) BETWEEN 15 AND 205),
    PRIMARY KEY(day_ms,scope,domain),
    FOREIGN KEY(day_ms,scope,domain)
        REFERENCES public.flow_reach_coverage(day_ms,scope,domain) ON DELETE CASCADE
);

CREATE FUNCTION public.flow_reach_floor_guard() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog AS $$
BEGIN
    IF TG_OP='DELETE' THEN
        IF OLD.enabled OR EXISTS(SELECT 1 FROM public.flow_reach_coverage)
           OR EXISTS(SELECT 1 FROM public.flow_engine_pages WHERE reach_binding IS NOT NULL)
           OR EXISTS(SELECT 1 FROM public.flow_engine_receipts WHERE reach_claim IS NOT NULL) THEN
            RAISE EXCEPTION 'disable and drain reach first' USING ERRCODE='23514';
        END IF;
        RETURN OLD;
    END IF;
    IF NEW.valid_from_ms<OLD.valid_from_ms THEN
        RAISE EXCEPTION 'erasure floor cannot decrease' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER flow_reach_guard BEFORE UPDATE OR DELETE ON public.flow_reach_policy
    FOR EACH ROW EXECUTE FUNCTION public.flow_reach_floor_guard();

CREATE FUNCTION public.flow_reach_invalidate() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog AS $$
BEGIN
    UPDATE public.flow_reach_policy SET valid_from_ms=GREATEST(valid_from_ms,
      (floor(extract(epoch FROM clock_timestamp())/86400)::bigint+1)*86400000)
    WHERE singleton AND invalidate_on_delete;
    RETURN OLD;
END $$;
REVOKE ALL ON FUNCTION public.flow_reach_invalidate() FROM PUBLIC;
CREATE TRIGGER flow_reach_user_erasure AFTER DELETE ON public.users
    FOR EACH ROW EXECUTE FUNCTION public.flow_reach_invalidate();

REVOKE ALL ON public.flow_reach_policy,public.flow_reach_coverage,public.flow_reach_sketch FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        REVOKE ALL ON public.flow_reach_policy FROM tor_app;
        GRANT SELECT ON public.flow_reach_policy TO tor_app;
        GRANT SELECT,INSERT,UPDATE,DELETE ON public.flow_reach_coverage,public.flow_reach_sketch TO tor_app;
        REVOKE ALL ON FUNCTION public.flow_reach_invalidate() FROM tor_app;
    END IF;
END $$;
