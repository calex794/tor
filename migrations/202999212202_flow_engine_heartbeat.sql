-- Page-local foreground claims: one monotonic 29-bit mask in the existing page row.
-- No user identity, extra raw events, persistent session, book or campaign linkage.
ALTER TABLE public.flow_engine_pages ADD COLUMN heartbeat_mask integer NOT NULL DEFAULT 0
    CHECK (heartbeat_mask BETWEEN 0 AND 536870911);

CREATE FUNCTION public.flow_engine_heartbeat_guard() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF (OLD.heartbeat_mask & ~NEW.heartbeat_mask)<>0 THEN
        RAISE EXCEPTION 'nonmonotonic heartbeat mask' USING ERRCODE='23514';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER flow_engine_heartbeat_monotonic BEFORE UPDATE OF heartbeat_mask
    ON public.flow_engine_pages FOR EACH ROW EXECUTE FUNCTION public.flow_engine_heartbeat_guard();

-- One global issuance-hour bucket. Only pages with observed claims contribute;
-- neither time nor page count represents coverage of all visitors.
CREATE TABLE public.flow_engine_heartbeat_hourly (
    bucket_ms bigint PRIMARY KEY CHECK (bucket_ms>=0 AND bucket_ms%3600000=0),
    observed_pages bigint NOT NULL CHECK (observed_pages>0),
    observed_slots bigint NOT NULL CHECK (observed_slots BETWEEN observed_pages AND 29*observed_pages)
);
