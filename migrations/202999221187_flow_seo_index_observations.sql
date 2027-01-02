-- SEO-AUTO-01 / FLOW-07: one reserved read-only provider observation per UTC day.
-- No chapter URL, raw provider response, credentials, reader identity or outbox.
CREATE TABLE flow_seo_index_observations (
    provider text NOT NULL CHECK(provider IN ('google','yandex')),
    day date NOT NULL CHECK(day BETWEEN date '2000-01-01' AND date '2100-12-31'),
    source_id bigint NOT NULL REFERENCES flow_seo_sources(id) ON DELETE CASCADE,
    started_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    finished_at timestamptz,
    state text NOT NULL DEFAULT 'running' CHECK(state IN ('running','available','no_data','error')),
    observation jsonb,
    last_error text CHECK(last_error IN ('invalid','unavailable','authorization','rate_limited','stale','invalid_response')),
    PRIMARY KEY(provider,day),
    CHECK((state='running') = (finished_at IS NULL)),
    CHECK((state='available') = (observation IS NOT NULL)),
    CHECK(observation IS NULL OR (jsonb_typeof(observation)='object' AND octet_length(observation::text)<=2048)),
    CHECK((state='error') = (last_error IS NOT NULL))
);
CREATE INDEX flow_seo_index_observations_source ON flow_seo_index_observations(source_id,day DESC);
