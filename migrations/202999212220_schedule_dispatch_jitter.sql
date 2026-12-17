-- Preserve nominal occurrence identity and existing exact-mode indexes.
-- Stable per book and queue domain, independent of process, revision or day.
-- UTC timestamp arithmetic avoids timezone/DST-dependent generated values.
CREATE FUNCTION tor_schedule_jitter_seconds(book_key BIGINT, queue_domain TEXT)
RETURNS INTEGER
LANGUAGE SQL IMMUTABLE STRICT PARALLEL SAFE
SET search_path = pg_catalog
AS $$
    SELECT (get_byte(digest,0)*65536 + get_byte(digest,1)*256
            + get_byte(digest,2)) % 301
    FROM (SELECT decode(md5(queue_domain || ':' || book_key::text),'hex') AS digest) AS h
$$;

ALTER TABLE book_paid_free_opening_slots
    ADD COLUMN dispatch_at TIMESTAMPTZ GENERATED ALWAYS AS (
        ((target_at AT TIME ZONE 'UTC') +
          make_interval(secs => tor_schedule_jitter_seconds(book_id,'drop-u-v1')::double precision))
        AT TIME ZONE 'UTC'
    ) STORED;

ALTER TABLE book_delayed_publication_settings
    ADD COLUMN dispatch_at TIMESTAMPTZ GENERATED ALWAYS AS (
        ((next_slot_at AT TIME ZONE 'UTC') +
          make_interval(secs => tor_schedule_jitter_seconds(book_id,'s058-v1')::double precision))
        AT TIME ZONE 'UTC'
    ) STORED;

-- A previously acquired lease wins over initial dispatch time. Existing
-- retries must not draw a new delay or lose the original occurrence.
CREATE INDEX book_paid_free_opening_slots_dispatch_due
    ON book_paid_free_opening_slots
    ((COALESCE(lease_expires_at,dispatch_at)),target_at,book_id,policy_revision)
    WHERE closed_at IS NULL AND policy_invalidated_at IS NULL
      AND verified_chapters < planned_chapters;

CREATE INDEX book_delayed_publication_dispatch_due_idx
    ON book_delayed_publication_settings (dispatch_at,book_id)
    WHERE enabled;
