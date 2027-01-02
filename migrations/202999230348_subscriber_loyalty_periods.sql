-- SUBSCRIBER-LOYALTY-01 / E-05: extend the existing follow history.
-- No reconstruction of old closed periods. Only an explicit new unfollow
-- opens a grace window. Existing active intervals remain valid.
ALTER TABLE creator_follow_periods
    ADD COLUMN prior_active_microseconds BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN loyalty_root_period_id BIGINT
        REFERENCES creator_follow_periods(id) ON DELETE CASCADE,
    ADD COLUMN restore_allowed BOOLEAN NOT NULL DEFAULT FALSE,
    ADD CONSTRAINT creator_follow_loyalty_prior_nonnegative
        CHECK (prior_active_microseconds >= 0),
    ADD CONSTRAINT creator_follow_loyalty_root
        CHECK (
            (loyalty_root_period_id IS NULL AND prior_active_microseconds = 0)
            OR (loyalty_root_period_id IS NOT NULL AND loyalty_root_period_id < id)
        ),
    ADD CONSTRAINT creator_follow_loyalty_closed_grace
        CHECK (NOT restore_allowed OR ended_at IS NOT NULL);

-- The latest physical period is a bounded indexed lookup, not a history sum.
CREATE INDEX creator_follow_loyalty_latest
    ON creator_follow_periods (follower_user_id, creator_user_id, id DESC);

-- Duration, not a local calendar day. Exactly 24 hours is outside the window.
CREATE FUNCTION tor_creator_follow_can_restore(closed_at TIMESTAMPTZ, observed_at TIMESTAMPTZ)
RETURNS BOOLEAN LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT observed_at - closed_at >= interval '0 seconds'
       AND observed_at - closed_at < interval '24 hours';
$$;

COMMENT ON COLUMN creator_follow_periods.prior_active_microseconds IS
    'Exact active duration accumulated before this physical period within the same loyalty chain; never counts unfollow gaps.';
COMMENT ON COLUMN creator_follow_periods.loyalty_root_period_id IS
    'NULL for a new acquisition; otherwise the original period of the restored loyalty chain. Physical periods retain their own source and timestamps.';
COMMENT ON COLUMN creator_follow_periods.restore_allowed IS
    'An explicit close after SUBSCRIBER-LOYALTY-01 permits a strictly less than 24 hour restoration; not an active subscription or entitlement.';
