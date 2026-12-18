-- FLOW-SESSION B4. Empty until a trusted issuer authorizes a reading scope.
-- UTC seconds. No account, login digest, client identifier or bearer token.
CREATE TABLE public.flow_reading_sessions (
    sid bigint PRIMARY KEY CHECK (sid > 0),
    epoch bigint NOT NULL CHECK (epoch > 0),
    started_at bigint NOT NULL CHECK (started_at >= 0),
    last_seen bigint NOT NULL CHECK (last_seen >= started_at AND last_seen < started_at + 86400),
    due_at bigint GENERATED ALWAYS AS (least(last_seen + 1800, started_at + 86400)) STORED,
    closed_at bigint CHECK (closed_at >= last_seen)
);
CREATE INDEX flow_reading_due ON public.flow_reading_sessions(due_at, sid) WHERE closed_at IS NULL;
CREATE INDEX flow_reading_ttl ON public.flow_reading_sessions(closed_at, sid) WHERE closed_at IS NOT NULL;

-- Only the issuer mutates these rows, under the parent session lock.
-- A grant authenticates the parent epoch/start and a transient binding.
CREATE TABLE public.flow_reading_grants (
    digest bytea PRIMARY KEY CHECK (octet_length(digest) = 32),
    sid bigint NOT NULL REFERENCES public.flow_reading_sessions ON DELETE CASCADE,
    ordinal smallint NOT NULL CHECK (ordinal BETWEEN 1 AND 1024),
    edition bigint NOT NULL CHECK (edition > 0),
    key_id bigint NOT NULL CHECK (key_id BETWEEN 1 AND 4294967295),
    issued_at bigint NOT NULL CHECK (issued_at >= 0),
    expires_at bigint NOT NULL CHECK (expires_at > issued_at AND expires_at <= issued_at + 900),
    UNIQUE (sid, ordinal)
);
-- CI and VPS grant DML by default. Keep the collector out of issuance.
-- Fresh migration smoke databases may have no runtime role.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'tor_app') THEN
        REVOKE INSERT, UPDATE, DELETE ON public.flow_reading_grants FROM tor_app;
        REVOKE INSERT, UPDATE ON public.flow_reading_sessions FROM tor_app;
        GRANT UPDATE (last_seen, closed_at) ON public.flow_reading_sessions TO tor_app;
    END IF;
END $$;

-- One bounded record per grant, up to 64 exact 19-byte canonical payloads.
-- A subset of the union is insufficient evidence of an earlier ACK.
CREATE TABLE public.flow_reading_receipts (
    digest bytea PRIMARY KEY REFERENCES public.flow_reading_grants ON DELETE CASCADE,
    frames bytea NOT NULL CHECK (octet_length(frames) BETWEEN 19 AND 1216
                               AND octet_length(frames) % 19 = 0)
);
CREATE TABLE public.flow_reading_time (
    sid bigint NOT NULL REFERENCES public.flow_reading_sessions ON DELETE CASCADE,
    window_slot bigint NOT NULL CHECK (window_slot >= 0 AND window_slot % 30 = 0),
    foreground integer NOT NULL CHECK (foreground BETWEEN 1 AND 1073741823),
    engaged integer NOT NULL CHECK (engaged >= 0 AND (engaged & ~foreground) = 0),
    PRIMARY KEY (sid, window_slot)
);
CREATE TABLE public.flow_reading_editions (
    sid bigint NOT NULL REFERENCES public.flow_reading_sessions ON DELETE CASCADE,
    edition bigint NOT NULL CHECK (edition > 0),
    segments integer NOT NULL CHECK (segments BETWEEN 1 AND 65535),
    PRIMARY KEY (sid, edition)
);
-- Anonymous UTC finalization day. No per-reader or per-edition dimensions.
CREATE TABLE public.flow_reading_daily (
    close_day bigint PRIMARY KEY,
    sessions bigint NOT NULL CHECK (sessions > 0),
    foreground_slots bigint NOT NULL CHECK (foreground_slots >= 0),
    engaged_slots bigint NOT NULL CHECK (engaged_slots BETWEEN 0 AND foreground_slots),
    edition_count bigint NOT NULL CHECK (edition_count >= 0),
    segment_bits bigint NOT NULL CHECK (segment_bits >= 0)
);
