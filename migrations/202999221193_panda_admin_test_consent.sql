-- I/G F60 / CORE-003/006. Test-only consent CAS and local outbox staging.
-- Trusted TOR web service supplies the active session digest after CSRF.
-- No route, production event, arbitrary text, recipient or business mutation.
ALTER TABLE public.panda_delivery_intents ADD COLUMN test_request_id uuid
    CHECK (test_request_id IS NULL OR purpose='admin_test');
CREATE UNIQUE INDEX panda_admin_test_request_once
    ON public.panda_delivery_intents(bot_id,recipient_user_id,test_request_id)
    WHERE test_request_id IS NOT NULL;
CREATE INDEX panda_admin_test_request_recent
    ON public.panda_delivery_intents(bot_id,recipient_user_id,created_at DESC)
    WHERE purpose='admin_test';

-- Common locked snapshot: the session determines the actor. A posted binding
-- or bot is only an exact reference, never a permission or new destination.
-- Missing rows mean paused/off, revision 0. Keep opt-out available even if
-- the bot is disabled or contact is blocked. Never re-enable implicitly.
CREATE FUNCTION public.panda_admin_test_notification_context(
    p_session_digest bytea,p_bot bigint,p_binding bigint
) RETURNS TABLE(actor bigint,contact_ready boolean,paused boolean,
    channel_revision bigint,mode text,category_revision bigint)
LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_enabled boolean;
    v_available boolean;
    v_paused boolean;
    v_channel bigint;
    v_mode text;
    v_category bigint;
BEGIN
    SELECT a.actor INTO v_user FROM public.panda_admin_test_web_actor(p_session_digest) a;
    IF NOT FOUND THEN RETURN; END IF;
    SELECT s.enabled INTO v_enabled FROM public.panda_poll_streams s
    WHERE s.bot_id=p_bot AND s.stage='test' AND s.profile='admin' FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;
    PERFORM 1 FROM public.panda_identity_bindings b
    WHERE b.id=p_binding AND b.stage='test' AND b.user_id=v_user
      AND b.revoked_at IS NULL FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;
    SELECT (c.status='available' AND c.chat_id=c.telegram_user_id)
    INTO v_available FROM public.panda_bot_contacts c
    WHERE c.binding_id=p_binding AND c.bot_id=p_bot AND c.stage='test' FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;
    SELECT c.paused,c.revision INTO v_paused,v_channel
    FROM public.panda_notification_channels c
    WHERE c.binding_id=p_binding AND c.bot_id=p_bot FOR UPDATE;
    IF NOT FOUND THEN v_paused := true; v_channel := 0; END IF;
    SELECT p.mode,p.revision INTO v_mode,v_category
    FROM public.panda_notification_preferences p
    WHERE p.binding_id=p_binding AND p.bot_id=p_bot AND p.category='admin_test' FOR UPDATE;
    IF NOT FOUND THEN v_mode := 'off'; v_category := 0; END IF;
    RETURN QUERY SELECT v_user,(v_enabled AND v_available),v_paused,v_channel,v_mode,v_category;
END;
$$;

-- An explicit change needs both exact revisions and the active binding.
-- This narrow slice admits off/immediate only; digest is not implemented.
-- Advancing both revisions fences stale buttons and concurrent web saves.
CREATE FUNCTION public.panda_admin_test_set_consent(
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
       OR (NOT current_state.contact_ready AND (NOT p_paused OR p_mode<>'off')) THEN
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
    END IF;
    RETURN true;
END;
$$;

-- Explicit test request from the same authorized actor; no generic outbox
-- injection. The UUID is a client idempotency key, not an authorization key.
-- One local transaction writes the source, intent and local consumer receipt.
-- Its delivered_at means *staged locally*, never "sent to Telegram".
CREATE FUNCTION public.panda_admin_test_enqueue(
    p_session_digest bytea,p_bot bigint,p_binding bigint,
    p_channel_revision bigint,p_category_revision bigint,p_request uuid
) RETURNS bigint LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    current_state record;
    v_previous public.panda_delivery_intents%ROWTYPE;
    v_event uuid;
    v_intent bigint;
    v_now timestamptz;
    v_key text;
BEGIN
    IF p_request IS NULL OR p_request='00000000-0000-0000-0000-000000000000'::uuid
       OR p_channel_revision IS NULL OR p_category_revision IS NULL THEN RETURN NULL; END IF;
    SELECT * INTO current_state
    FROM public.panda_admin_test_notification_context(p_session_digest,p_bot,p_binding);
    IF NOT FOUND THEN RETURN NULL; END IF;
    IF NOT current_state.contact_ready OR current_state.paused
       OR current_state.mode<>'immediate'
       OR current_state.channel_revision<>p_channel_revision
       OR current_state.category_revision<>p_category_revision THEN RETURN NULL; END IF;

    -- Idempotency survives source retention while the delivery ledger exists.
    -- A relink must never retarget an earlier request.
    SELECT i.* INTO v_previous FROM public.panda_delivery_intents i
    WHERE i.bot_id=p_bot AND i.recipient_user_id=current_state.actor
      AND i.test_request_id=p_request FOR SHARE;
    IF FOUND THEN
        IF v_previous.binding_revision=p_binding THEN RETURN v_previous.id; END IF;
        RETURN NULL;
    END IF;

    v_now := clock_timestamp();
    -- Provisional test admission: one new request per minute per recipient
    -- and bot, no parallel current work for that exact test recipient.
    IF EXISTS (
        SELECT 1 FROM public.panda_delivery_intents i
        WHERE i.bot_id=p_bot AND i.recipient_user_id=current_state.actor AND i.purpose='admin_test'
          AND (i.created_at>v_now-interval '60 seconds'
            OR (i.status IN ('pending','deferred','leased','handoff') AND i.expires_at>v_now))
    ) THEN RETURN NULL; END IF;
    v_key := format('panda-admin-test:%s:%s:%s',p_bot,current_state.actor,p_request);
    INSERT INTO public.outbox_events(event_type,schema_version,aggregate_kind,aggregate_id,
        dedupe_key,payload,required_consumers,created_at)
    VALUES('PandaAdminTestNotification',1,'user',current_state.actor,v_key,'{}',
        ARRAY['panda-admin-test-stage-v1'],v_now)
    ON CONFLICT (dedupe_key) DO NOTHING RETURNING id INTO v_event;
    IF v_event IS NULL THEN RETURN NULL; END IF;
    v_intent := public.panda_stage_delivery(p_bot,v_event,'admin_test',current_state.actor,
        p_binding,0::smallint,v_now,v_now+interval '10 minutes');
    IF v_intent IS NULL THEN
        RAISE EXCEPTION 'test intent staging failed' USING ERRCODE='23514';
    END IF;
    UPDATE public.panda_delivery_intents SET test_request_id=p_request WHERE id=v_intent;
    INSERT INTO public.event_deliveries(consumer,event_id)
    VALUES('panda-admin-test-stage-v1',v_event);
    UPDATE public.outbox_events SET delivered_at=clock_timestamp()
    WHERE id=v_event AND NOT EXISTS (
        SELECT 1 FROM unnest(required_consumers) AS consumer(name)
        WHERE NOT EXISTS (SELECT 1 FROM public.event_deliveries d
            WHERE d.event_id=v_event AND d.consumer=consumer.name)
    );
    IF NOT FOUND THEN RAISE EXCEPTION 'test staging receipt incomplete' USING ERRCODE='23514'; END IF;
    RETURN v_intent;
END;
$$;
