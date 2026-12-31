-- S060. One global provider lease and cooldown across worker restarts.
-- Per-URL revisions/leases remain the authority for settling queue items.
CREATE TABLE seo_indexnow_sender (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    lease_epoch bigint NOT NULL DEFAULT 0 CHECK (lease_epoch>=0),
    lease_until timestamptz,
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    last_attempt_at timestamptz,
    last_outcome text CHECK (last_outcome IN ('accepted','key_pending','key_unavailable','retry','rejected')),
    last_http_status integer CHECK (last_http_status BETWEEN 100 AND 599)
);
INSERT INTO seo_indexnow_sender(singleton) VALUES(true);
