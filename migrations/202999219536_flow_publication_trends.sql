-- Read existing B/C facts. No collector or change to reader/publisher writes.
-- The migration verifier also applies multiple files in one transaction.
-- Finish the preceding release-fact backfill's deferred FK checks before
-- building an index; restore the normal deferral immediately afterwards.
SET CONSTRAINTS public.home_release_fact_source_fk IMMEDIATE;
CREATE INDEX flow_home_release_book_time
    ON public.home_release_facts(book_id,released_at);
SET CONSTRAINTS public.home_release_fact_source_fk DEFERRED;
CREATE INDEX flow_demand_book_time
    ON public.reader_continuation_demand(book_id,created_at);
CREATE INDEX flow_demand_site_time
    ON public.reader_continuation_demand(created_at);

-- Closed UTC day snapshots. NULL means source cap exceeded, not zero.
CREATE TABLE public.flow_publication_daily (
    day date PRIMARY KEY,
    releases bigint CHECK (releases>=0),
    requests bigint CHECK (requests>=0),
    measured_at timestamptz NOT NULL
);
