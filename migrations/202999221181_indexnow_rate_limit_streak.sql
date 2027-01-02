-- INDEXNOW-RESILIENCE-01 / S060: one bounded provider-wide counter.
-- The singleton's existing deadline and lease survive the additive upgrade.
ALTER TABLE seo_indexnow_sender
    ADD COLUMN rate_limit_streak integer NOT NULL DEFAULT 0
        CHECK (rate_limit_streak BETWEEN 0 AND 12);

-- The old schema retained only the last outcome, not the complete history.
-- Seed one known rate-limit response without changing any existing deadline.
UPDATE seo_indexnow_sender SET rate_limit_streak=1
WHERE singleton AND last_outcome='retry' AND last_http_status=429;
