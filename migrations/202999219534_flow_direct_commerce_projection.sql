-- Optional FLOW reporting, never an accounting authority. The only checkout
-- overhead is one narrow work-key append per immutable posting. No hot daily
-- counter or catalogue scan is added to a purchase/refund/swap transaction.
-- History is seeded asynchronously after the migration, in keyset batches.
SET LOCAL lock_timeout='250ms';

CREATE TABLE public.flow_commerce_pending (
    kind SMALLINT NOT NULL CHECK (kind BETWEEN 1 AND 3),
    purchase_id BIGINT NOT NULL CHECK (purchase_id>0),
    PRIMARY KEY(kind,purchase_id)
);

CREATE TABLE public.flow_commerce_state (
    singleton BOOLEAN PRIMARY KEY DEFAULT true CHECK (singleton),
    phase SMALLINT NOT NULL CHECK (phase BETWEEN 1 AND 4),
    after_purchase BIGINT NOT NULL CHECK (after_purchase>=0),
    sales_ceiling BIGINT NOT NULL,
    refunds_ceiling BIGINT NOT NULL,
    swaps_ceiling BIGINT NOT NULL
);

CREATE TABLE public.flow_commerce_daily (
    day DATE PRIMARY KEY,
    purchases BIGINT NOT NULL CHECK (purchases>=0),
    gross_minor BIGINT NOT NULL CHECK (gross_minor>=0),
    refunds BIGINT NOT NULL CHECK (refunds>=0),
    refunded_minor BIGINT NOT NULL CHECK (refunded_minor>=0),
    swaps BIGINT NOT NULL CHECK (swaps>=0),
    swapped_minor BIGINT NOT NULL CHECK (swapped_minor>=0),
    platform_net_minor BIGINT NOT NULL,
    creator_net_minor BIGINT NOT NULL
);

CREATE FUNCTION public.flow_commerce_enqueue()
RETURNS trigger LANGUAGE plpgsql SET search_path=pg_catalog,public AS $$
DECLARE
    source_id BIGINT;
BEGIN
    IF TG_ARGV[0]='3' THEN
        source_id := NEW.source_purchase_id;
    ELSE
        source_id := NEW.purchase_id;
    END IF;
    INSERT INTO public.flow_commerce_pending(kind,purchase_id)
        VALUES(TG_ARGV[0]::smallint,source_id) ON CONFLICT DO NOTHING;
    RETURN NEW;
END;
$$;

-- These triggers and the initial ceilings commit together. CREATE TRIGGER
-- fences concurrent writers; all subsequently committed keys are queued even
-- if their purchase ID is lower than a captured ceiling.
CREATE TRIGGER flow_commerce_sale_pending
    AFTER INSERT ON public.finance_chapter_postings
    FOR EACH ROW EXECUTE FUNCTION public.flow_commerce_enqueue('1');
CREATE TRIGGER flow_commerce_refund_pending
    AFTER INSERT ON public.finance_direct_refund_postings
    FOR EACH ROW EXECUTE FUNCTION public.flow_commerce_enqueue('2');
CREATE TRIGGER flow_commerce_swap_pending
    AFTER INSERT ON public.finance_direct_swap_postings
    FOR EACH ROW EXECUTE FUNCTION public.flow_commerce_enqueue('3');

INSERT INTO public.flow_commerce_state
    (phase,after_purchase,sales_ceiling,refunds_ceiling,swaps_ceiling)
VALUES (1,0,
    coalesce((SELECT purchase_id FROM public.finance_chapter_postings ORDER BY purchase_id DESC LIMIT 1),0),
    coalesce((SELECT purchase_id FROM public.finance_direct_refund_postings ORDER BY purchase_id DESC LIMIT 1),0),
    coalesce((SELECT source_purchase_id FROM public.finance_direct_swap_postings ORDER BY source_purchase_id DESC LIMIT 1),0));
