-- I/G CORE-003: test-only claim and exact receipt fences.
-- A moved destination is not retained or reused: only a keyed evidence tag.
ALTER TABLE public.panda_delivery_attempts ADD COLUMN moved_target_tag bytea
    CHECK (moved_target_tag IS NULL OR
        (outcome IS NOT DISTINCT FROM 'moved' AND octet_length(moved_target_tag)=32));

CREATE FUNCTION public.panda_claim_admin_test_delivery(
    p_bot bigint,p_profile text,p_stage text
) RETURNS TABLE(intent bigint,epoch bigint,binding_revision bigint)
LANGUAGE sql VOLATILE SECURITY INVOKER AS $$
    WITH candidate AS (
        SELECT i.id FROM public.panda_delivery_intents i
        JOIN public.panda_poll_streams s ON s.bot_id=i.bot_id
        WHERE i.bot_id=p_bot AND s.profile=p_profile AND s.stage=p_stage AND s.enabled
          AND p_profile='admin' AND p_stage='test' AND i.purpose='admin_test'
          AND i.status IN ('pending','deferred','leased') AND i.attempts<12
          AND i.due_at<=clock_timestamp() AND i.expires_at>clock_timestamp()
          AND (i.lease_until IS NULL OR i.lease_until<=clock_timestamp())
        ORDER BY i.due_at,i.priority DESC,i.id
        FOR UPDATE OF i SKIP LOCKED LIMIT 1
    )
    UPDATE public.panda_delivery_intents i
    SET status='leased',epoch=i.epoch+1,lease_until=clock_timestamp()+interval '60 seconds'
    FROM candidate WHERE i.id=candidate.id
    RETURNING i.id,i.epoch,i.binding_revision
$$;

CREATE FUNCTION public.panda_record_admin_test_delivery(
    p_bot bigint,p_profile text,p_stage text,p_intent bigint,p_epoch bigint,p_revision bigint,
    p_attempt bigint,p_outcome text,p_message bigint,p_retry bigint,p_moved_tag bytea
) RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    a public.panda_delivery_attempts%ROWTYPE;
    v_recorded boolean;
BEGIN
    IF p_profile IS DISTINCT FROM 'admin' OR p_stage IS DISTINCT FROM 'test'
       OR p_outcome IS NULL
       OR ((p_outcome='moved') <> (p_moved_tag IS NOT NULL))
       OR (p_moved_tag IS NOT NULL AND octet_length(p_moved_tag)<>32) THEN
        RETURN false;
    END IF;
    -- Record past evidence even if recipient eligibility has changed.
    PERFORM 1 FROM public.panda_delivery_intents i
    JOIN public.panda_poll_streams s ON s.bot_id=i.bot_id
    WHERE i.id=p_intent AND i.bot_id=p_bot AND i.binding_revision=p_revision
        AND i.purpose='admin_test' AND s.profile=p_profile AND s.stage=p_stage
    FOR UPDATE OF i;
    IF NOT FOUND THEN RETURN false; END IF;
    SELECT * INTO a FROM public.panda_delivery_attempts
    WHERE id=p_attempt AND intent_id=p_intent AND epoch=p_epoch FOR UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;
    IF a.outcome IS NOT NULL AND a.moved_target_tag IS DISTINCT FROM p_moved_tag THEN
        RETURN false;
    END IF;
    v_recorded := public.panda_record_delivery(p_bot,p_profile,p_stage,p_intent,p_epoch,
        p_attempt,p_outcome,p_message,p_retry);
    IF v_recorded AND p_moved_tag IS NOT NULL AND a.outcome IS NULL THEN
        UPDATE public.panda_delivery_attempts SET moved_target_tag=p_moved_tag WHERE id=p_attempt;
    END IF;
    RETURN v_recorded;
END;
$$;
