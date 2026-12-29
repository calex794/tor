-- Read-only FLOW reporting, not Layer accounting, allocations or payouts.
-- Purchases use purchased_at; access revocations use their own created_at.
-- An access revocation is NOT evidence that money has been returned.
SET LOCAL lock_timeout='250ms';

CREATE TABLE public.flow_layer_sales_pending (
    kind SMALLINT NOT NULL CHECK (kind IN (1,2)),
    term_id BIGINT NOT NULL CHECK (term_id>0),
    PRIMARY KEY(kind,term_id)
);
CREATE TABLE public.flow_layer_sales_state (
    singleton BOOLEAN PRIMARY KEY DEFAULT true CHECK (singleton),
    phase SMALLINT NOT NULL CHECK (phase BETWEEN 1 AND 3),
    after_term BIGINT NOT NULL CHECK (after_term>=0),
    terms_ceiling BIGINT NOT NULL,
    revocations_ceiling BIGINT NOT NULL
);
-- Scope 0 is the site total. Positive scopes are individual Layer IDs.
CREATE TABLE public.flow_layer_sales_daily (
    scope BIGINT NOT NULL CHECK (scope>=0),
    day DATE NOT NULL,
    prepaid BIGINT NOT NULL CHECK (prepaid>=0),
    lifetime BIGINT NOT NULL CHECK (lifetime>=0),
    prepaid_minor BIGINT NOT NULL CHECK (prepaid_minor>=0),
    lifetime_minor BIGINT NOT NULL CHECK (lifetime_minor>=0),
    refund_revocations BIGINT NOT NULL CHECK (refund_revocations>=0),
    chargeback_revocations BIGINT NOT NULL CHECK (chargeback_revocations>=0),
    fraud_revocations BIGINT NOT NULL CHECK (fraud_revocations>=0),
    legal_revocations BIGINT NOT NULL CHECK (legal_revocations>=0),
    PRIMARY KEY(scope,day)
);

CREATE FUNCTION public.flow_layer_sales_enqueue()
RETURNS trigger LANGUAGE plpgsql SET search_path=pg_catalog,public AS $$
DECLARE
    source_id BIGINT;
BEGIN
    IF TG_ARGV[0]='1' THEN
        source_id := NEW.id;
    ELSE
        source_id := NEW.term_id;
    END IF;
    INSERT INTO public.flow_layer_sales_pending(kind,term_id)
        VALUES(TG_ARGV[0]::smallint,source_id) ON CONFLICT DO NOTHING;
    RETURN NEW;
END;
$$;

-- Fenced historical ceilings plus transactional live keys. Backfill never
-- scans during migration; no synchronous daily-counter lock on checkout.
CREATE TRIGGER flow_layer_sales_term_pending
    AFTER INSERT ON public.commerce_layer_terms
    FOR EACH ROW EXECUTE FUNCTION public.flow_layer_sales_enqueue('1');
CREATE TRIGGER flow_layer_sales_revocation_pending
    AFTER INSERT ON public.commerce_layer_term_revocations
    FOR EACH ROW EXECUTE FUNCTION public.flow_layer_sales_enqueue('2');

INSERT INTO public.flow_layer_sales_state
    (phase,after_term,terms_ceiling,revocations_ceiling)
VALUES (1,0,
    coalesce((SELECT id FROM public.commerce_layer_terms ORDER BY id DESC LIMIT 1),0),
    coalesce((SELECT term_id FROM public.commerce_layer_term_revocations ORDER BY term_id DESC LIMIT 1),0));
