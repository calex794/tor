-- F-08/S060: durable URL-level notification state, never a read grant.
-- Empty on upgrade; no backfill, automatic dispatch or source mutation.
CREATE TABLE seo_indexnow_urls (
    path text PRIMARY KEY CHECK (
        octet_length(path) BETWEEN 1 AND 2416
        AND (path ~ '^/(books|reader)/[1-9][0-9]{0,8}$'
             OR path ~ '^/catalog[?](genre|tag|fandom)=([A-Za-z0-9._~-]|%[0-9A-F]{2})+$')
    ),
    public_fingerprint bytea CHECK (
        public_fingerprint IS NULL OR octet_length(public_fingerprint)=32
    ),
    last_modified_at timestamptz,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision>0),
    pending boolean NOT NULL,
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    attempts bigint NOT NULL DEFAULT 0 CHECK (attempts>=0),
    lease_epoch bigint NOT NULL DEFAULT 0 CHECK (lease_epoch>=0),
    lease_until timestamptz,
    accepted_at timestamptz,
    CHECK (pending OR lease_until IS NULL),
    CHECK (public_fingerprint IS NOT NULL OR last_modified_at IS NULL)
);
CREATE INDEX seo_indexnow_due ON seo_indexnow_urls(next_attempt_at,path)
    WHERE pending;
