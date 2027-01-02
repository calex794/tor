-- F56: trusted Admin/test private message consumer. Evidence only.
-- The web password proof remains the only finalization authority.
ALTER TABLE public.panda_link_challenges
    ADD COLUMN admin_test_attached_update_id bigint,
    ADD COLUMN admin_test_confirmed_update_id bigint,
    ADD CONSTRAINT panda_admin_test_link_update_shape CHECK (
        (admin_test_attached_update_id IS NULL OR (
            stage='test' AND direction='web' AND telegram_user_id IS NOT NULL
            AND admin_test_attached_update_id>=0
        )) AND (admin_test_confirmed_update_id IS NULL OR (
            admin_test_attached_update_id IS NOT NULL
            AND admin_test_confirmed_update_id>admin_test_attached_update_id
            AND bot_confirmed_at IS NOT NULL
        ))
    );

-- Only invoked after decrypting the exact authenticated inbox envelope
-- and validating the private human actor and fixed operator test target.
-- Retain evidence on the challenge, never the cleartext token or message.
CREATE FUNCTION public.panda_finish_admin_test_link_event(
    p_bot bigint,p_update bigint,p_envelope bytea,p_challenge bytea,
    p_actor bigint,p_event_date bigint,p_kind text
) RETURNS text LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    c public.panda_link_challenges%ROWTYPE;
    v_id uuid;
    v_result text := 'ignored';
BEGIN
    IF p_update IS NULL OR p_update NOT BETWEEN 0 AND 9007199254740990
       OR p_envelope IS NULL OR p_challenge IS NULL OR octet_length(p_challenge)<>32
       OR p_actor IS NULL OR p_actor NOT BETWEEN 1 AND 9007199254740991
       OR p_event_date IS NULL OR p_event_date<=0
       OR p_kind IS NULL OR p_kind NOT IN ('attach','confirm') THEN
        RAISE EXCEPTION 'invalid Admin test link event' USING ERRCODE='22023';
    END IF;
    -- Match delivery lock order: principal, A authority, then stream.
    PERFORM 1 FROM public.panda_service_principals p
    WHERE p.bot_id=p_bot AND p.enabled FOR SHARE;
    IF NOT FOUND THEN RETURN NULL; END IF;
    PERFORM pg_advisory_xact_lock(18001,1);
    IF NOT public.panda_admin_test_bot_ready(p_bot) THEN RETURN NULL; END IF;
    PERFORM 1 FROM public.panda_inbox i
    WHERE i.bot_id=p_bot AND i.update_id=p_update AND i.envelope=p_envelope
    FOR UPDATE;
    IF NOT FOUND THEN RETURN NULL; END IF;

    SELECT * INTO c FROM public.panda_link_challenges q
    WHERE q.bot_id=p_bot AND q.stage='test' AND q.direction='web'
      AND q.challenge_sha256=p_challenge AND q.cancelled_at IS NULL
      AND q.consumed_at IS NULL AND q.expires_at>clock_timestamp()
      AND p_event_date>=floor(extract(epoch FROM q.issued_at))
      AND p_event_date<=floor(extract(epoch FROM clock_timestamp()))+30;
    IF FOUND THEN
        IF p_kind='attach' AND c.admin_test_attached_update_id IS NULL
            AND c.bot_confirmed_at IS NULL THEN
            v_id := public.panda_admin_test_attach_link(p_bot,p_challenge,p_actor,p_actor);
            IF v_id=c.id THEN
                UPDATE public.panda_link_challenges SET admin_test_attached_update_id=p_update
                WHERE id=c.id;
                v_result := 'attached';
            END IF;
        ELSIF p_kind='confirm' AND c.telegram_user_id=p_actor
            AND c.admin_test_attached_update_id IS NOT NULL
            AND p_update>c.admin_test_attached_update_id
            AND c.admin_test_confirmed_update_id IS NULL
            AND c.bot_confirmed_at IS NULL THEN
            IF public.panda_admin_test_confirm_bot(c.id,p_bot,p_actor,p_actor) THEN
                UPDATE public.panda_link_challenges SET admin_test_confirmed_update_id=p_update
                WHERE id=c.id;
                v_result := 'confirmed';
            END IF;
        END IF;
    END IF;
    -- Only a recognized validated test link command reaches this function.
    -- Stale/replayed commands are terminally ignored; unknown business
    -- messages never reach it. Mutation and acknowledgement are atomic.
    DELETE FROM public.panda_inbox i WHERE i.bot_id=p_bot AND i.update_id=p_update;
    RETURN v_result;
END;
$$;
