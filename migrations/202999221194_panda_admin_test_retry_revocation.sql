-- F60: remember opt-out across an already handed-off attempt and late 429.
ALTER TABLE public.panda_delivery_intents ADD COLUMN retry_cancelled_at timestamptz
    CHECK (retry_cancelled_at IS NULL OR purpose='admin_test');

CREATE OR REPLACE FUNCTION public.panda_admin_test_set_consent(
    p_session_digest bytea,p_bot bigint,p_binding bigint,
    p_channel_revision bigint,p_category_revision bigint,p_paused boolean,p_mode text
) RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    current_state record;
    v_now timestamptz;
BEGIN
    IF p_paused IS NULL OR p_mode IS NULL OR p_mode NOT IN ('off','immediate')
       OR p_channel_revision IS NULL OR p_category_revision IS NULL
       OR p_channel_revision<0 OR p_category_revision<0 THEN RETURN false; END IF;
    SELECT * INTO current_state
    FROM public.panda_admin_test_notification_context(p_session_digest,p_bot,p_binding);
    IF NOT FOUND THEN RETURN false; END IF;
    IF current_state.channel_revision<>p_channel_revision
       OR current_state.category_revision<>p_category_revision
       OR (NOT current_state.contact_ready AND (NOT p_paused OR
            (p_mode='immediate' AND current_state.mode<>'immediate'))) THEN
        RETURN false;
    END IF;
    v_now := clock_timestamp();
    INSERT INTO public.panda_notification_channels(binding_id,bot_id,paused,changed_at)
    VALUES(p_binding,p_bot,p_paused,v_now)
    ON CONFLICT (binding_id,bot_id) DO UPDATE SET
        paused=excluded.paused,revision=panda_notification_channels.revision+1,changed_at=v_now;
    INSERT INTO public.panda_notification_preferences(binding_id,bot_id,category,mode,changed_at)
    VALUES(p_binding,p_bot,'admin_test',p_mode,v_now)
    ON CONFLICT (binding_id,bot_id,category) DO UPDATE SET
        mode=excluded.mode,revision=panda_notification_preferences.revision+1,changed_at=v_now;

    IF p_paused OR p_mode='off' THEN
        -- A handoff already committed is evidence, not a cancellable send.
        UPDATE public.panda_delivery_intents i
        SET status='cancelled',lease_until=NULL,finished_at=v_now
        WHERE i.bot_id=p_bot AND i.recipient_user_id=current_state.actor
          AND i.binding_revision=p_binding AND i.purpose='admin_test'
          AND i.status IN ('pending','deferred','leased');
        -- Record revocation across late 429, without erasing attempt evidence.
        UPDATE public.panda_delivery_intents i SET retry_cancelled_at=v_now
        WHERE i.bot_id=p_bot AND i.recipient_user_id=current_state.actor
          AND i.binding_revision=p_binding AND i.purpose='admin_test'
          AND i.status IN ('handoff','unknown') AND i.expires_at>v_now
          AND i.retry_cancelled_at IS NULL;
    END IF;
    RETURN true;
END;
$$;

CREATE OR REPLACE FUNCTION public.panda_record_admin_test_delivery(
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
    IF v_recorded AND p_outcome='rate_limited' THEN
        UPDATE public.panda_delivery_intents SET status='cancelled',lease_until=NULL,
            finished_at=clock_timestamp()
        WHERE id=p_intent AND status='deferred' AND retry_cancelled_at IS NOT NULL;
    END IF;
    RETURN v_recorded;
END;
$$;
