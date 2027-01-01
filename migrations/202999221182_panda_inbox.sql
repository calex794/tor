-- I / CORE-008. Private TOR persistence only. Provisioning is explicit and off
-- by default. Never grant a Telegram process access to the application DB.
CREATE TABLE public.panda_poll_streams (
    bot_id bigint PRIMARY KEY CHECK (bot_id > 0),
    profile text NOT NULL CHECK (profile IN ('admin','tor','promo')),
    stage text NOT NULL CHECK (stage IN ('test','production')),
    enabled boolean NOT NULL DEFAULT false,
    generation bigint NOT NULL DEFAULT 0 CHECK (generation >= 0),
    next_offset bigint NOT NULL DEFAULT 0 CHECK (next_offset >= 0),
    lease_until timestamptz,
    last_poll_at timestamptz,
    last_update_at timestamptz,
    UNIQUE (profile,stage)
);

CREATE TABLE public.panda_inbox (
    bot_id bigint NOT NULL REFERENCES public.panda_poll_streams(bot_id) ON DELETE RESTRICT,
    update_id bigint NOT NULL CHECK (update_id >= 0),
    received_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    envelope bytea NOT NULL CHECK (octet_length(envelope) BETWEEN 1 AND 8388608),
    PRIMARY KEY (bot_id,update_id)
);
COMMENT ON COLUMN public.panda_inbox.envelope IS
    'Bounded opaque payload. Only the authenticated TOR adapter may write validated, protected events. Never store raw tokens or file contents.';

-- Reserve exactly one request. A stalled poller loses its generation. No
-- connection stays open during network I/O. Claim only pre-provisioned bots.
CREATE FUNCTION public.panda_claim_poll(p_bot bigint, p_profile text, p_stage text)
RETURNS TABLE(epoch bigint, poll_offset bigint)
LANGUAGE sql VOLATILE SECURITY INVOKER AS $$
    UPDATE public.panda_poll_streams s
    SET generation = s.generation + 1,
        lease_until = clock_timestamp() + interval '90 seconds'
    WHERE s.bot_id = p_bot AND s.profile = p_profile AND s.stage = p_stage
      AND s.enabled AND (s.lease_until IS NULL OR s.lease_until <= clock_timestamp())
    RETURNING s.generation, s.next_offset
$$;

-- Caller submits only the authenticated scope and the complete ordered batch.
-- Derive the new cursor here, never trust a separate client-provided next ID.
CREATE FUNCTION public.panda_commit_poll(
    p_bot bigint, p_profile text, p_stage text, p_epoch bigint, p_offset bigint,
    p_ids bigint[], p_envelopes bytea[]
) RETURNS bigint LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_next bigint := p_offset;
    v_count integer := cardinality(p_ids);
    v_bytes bigint := 0;
    v_i integer;
BEGIN
    IF p_ids IS NULL OR p_envelopes IS NULL OR v_count > 50
       OR v_count <> cardinality(p_envelopes)
       OR (v_count > 0 AND (
           array_ndims(p_ids) <> 1 OR array_ndims(p_envelopes) <> 1
           OR array_lower(p_ids,1) <> 1 OR array_lower(p_envelopes,1) <> 1
       )) THEN
        RAISE EXCEPTION 'invalid poll batch' USING ERRCODE = '22023';
    END IF;
    FOR v_i IN 1..v_count LOOP
        IF p_ids[v_i] IS NULL OR p_ids[v_i] < v_next OR p_ids[v_i] = 9223372036854775807
           OR coalesce(octet_length(p_envelopes[v_i]),0) = 0 THEN
            RAISE EXCEPTION 'invalid poll entry' USING ERRCODE = '22023';
        END IF;
        v_next := p_ids[v_i] + 1;
        v_bytes := v_bytes + octet_length(p_envelopes[v_i]);
        IF v_bytes > 8388608 THEN
            RAISE EXCEPTION 'oversized poll batch' USING ERRCODE = '22023';
        END IF;
    END LOOP;

    -- The conditional update takes the stream lock and fences a concurrent
    -- claimant. A failed insert rolls the update back in the same statement.
    UPDATE public.panda_poll_streams s
    SET next_offset = v_next, lease_until = NULL, last_poll_at = clock_timestamp(),
        last_update_at = CASE WHEN v_count > 0 THEN clock_timestamp() ELSE s.last_update_at END
    WHERE s.bot_id = p_bot AND s.profile = p_profile AND s.stage = p_stage
      AND s.enabled AND s.generation = p_epoch AND s.next_offset = p_offset
      AND s.lease_until > clock_timestamp();
    IF NOT FOUND THEN
        RETURN NULL;
    END IF;

    -- Backpressure until TOR consumes pending entries. A raised exception
    -- rolls back the cursor and keeps the original lease available for retry.
    IF v_count > 0 AND EXISTS (
        SELECT 1 FROM (
            SELECT octet_length(envelope) AS bytes
            FROM public.panda_inbox WHERE bot_id = p_bot LIMIT 1025
        ) pending
        HAVING count(*) + v_count > 1024
           OR coalesce(sum(bytes),0) + v_bytes > 67108864
    ) THEN
        RAISE EXCEPTION 'panda inbox full' USING ERRCODE = '54000';
    END IF;
    INSERT INTO public.panda_inbox(bot_id,update_id,envelope)
    SELECT p_bot, incoming.id, incoming.payload FROM
        unnest(p_ids,p_envelopes) AS incoming(id,payload);
    RETURN v_next;
END;
$$;
