-- no-transaction
-- WORKER-01: restrict the probe and ordered page to legacy obligations.
-- SQLx runs this single statement outside a transaction so writers can continue.
CREATE INDEX CONCURRENTLY outbox_retirement_due ON public.outbox_events (id)
    WHERE required_consumers && ARRAY['recommendation-feedback-v1','flow-read-attribution-v1']
       OR (cardinality(required_consumers)=0 AND delivered_at IS NULL);
