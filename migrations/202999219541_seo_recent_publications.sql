-- no-transaction
-- S060 / F-08, F-13, G-10. Observe committed events without changing any
-- notification receipt, consumer list or retry contract. No source text.
CREATE INDEX CONCURRENTLY seo_recent_publications_idx
    ON public.outbox_events (created_at, id) INCLUDE (aggregate_id)
    WHERE event_type='ChapterPublished' AND aggregate_kind='chapter' AND schema_version=1;
