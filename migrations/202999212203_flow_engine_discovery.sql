-- Exact same-card co-observations, folded only at final page reap.
-- Existing aggregate rows lack finalized coverage; do not infer intersections.
ALTER TABLE public.flow_engine_hourly
    ADD COLUMN finalized_occurrences bigint NOT NULL DEFAULT 0,
    ADD COLUMN finalized_views bigint NOT NULL DEFAULT 0,
    ADD COLUMN finalized_clicks bigint NOT NULL DEFAULT 0,
    ADD COLUMN view_click_pairs bigint NOT NULL DEFAULT 0,
    ADD CONSTRAINT flow_engine_finalized_discovery_bounds CHECK (
        finalized_occurrences BETWEEN 0 AND opportunities
        AND finalized_views BETWEEN 0 AND LEAST(finalized_occurrences,views)
        AND finalized_clicks BETWEEN 0 AND LEAST(finalized_occurrences,clicks)
        AND finalized_occurrences-finalized_views<=expired_unobserved
        AND view_click_pairs BETWEEN 0 AND LEAST(finalized_views,finalized_clicks)
        AND view_click_pairs>=finalized_views-(finalized_occurrences-finalized_clicks)
    );
