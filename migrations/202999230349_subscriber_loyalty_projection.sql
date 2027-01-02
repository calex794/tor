-- One indexed current-state projection for profile, book and confirmation.
-- The input observation time is supplied by the calling server statement.
CREATE FUNCTION tor_creator_follow_loyalty_state(
    follower BIGINT, creator BIGINT, observed_at TIMESTAMPTZ
) RETURNS TABLE(
    period_id BIGINT, active BOOLEAN, active_seconds BIGINT,
    restore_seconds_remaining BIGINT, loyalty_root_period_id BIGINT
)
LANGUAGE sql STABLE STRICT AS $$
    WITH latest AS MATERIALIZED (
        SELECT p.id,p.started_at,p.ended_at,p.restore_allowed,
               p.prior_active_microseconds,p.loyalty_root_period_id
        FROM creator_follow_periods p
        WHERE p.follower_user_id=follower AND p.creator_user_id=creator
        ORDER BY p.id DESC LIMIT 1
    )
    SELECT id,ended_at IS NULL,
           (prior_active_microseconds +
             (EXTRACT(EPOCH FROM
                (COALESCE(ended_at,GREATEST(started_at,observed_at))-started_at))
                *1000000)::bigint)/1000000,
           CASE WHEN ended_at IS NOT NULL THEN
             CEIL(EXTRACT(EPOCH FROM (interval '24 hours'-(observed_at-ended_at))))::bigint
           END,
           COALESCE(latest.loyalty_root_period_id,id)
    FROM latest
    WHERE ended_at IS NULL OR (
        restore_allowed AND tor_creator_follow_can_restore(ended_at,observed_at)
    );
$$;

CREATE INDEX creator_follow_reader_restore_window
    ON creator_follow_periods (follower_user_id,ended_at DESC,id DESC)
    WHERE restore_allowed;

COMMENT ON FUNCTION tor_creator_follow_loyalty_state(BIGINT,BIGINT,TIMESTAMPTZ) IS
    'Actor-scoped display projection of latest active/restorable physical period; not purchase authority.';
