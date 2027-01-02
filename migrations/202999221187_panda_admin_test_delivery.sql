-- I/G / CORE-003, F60: narrow server-owned test notification authority.
-- No producer or user-facing preference mutation is installed by this migration.
-- Absent channel/category rows deny delivery; a contact never implies consent.
CREATE TABLE public.panda_notification_channels (
    binding_id bigint NOT NULL,
    bot_id bigint NOT NULL,
    paused boolean NOT NULL DEFAULT true,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision>0),
    changed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (binding_id,bot_id),
    FOREIGN KEY (binding_id,bot_id)
        REFERENCES public.panda_bot_contacts(binding_id,bot_id) ON DELETE CASCADE
);

CREATE TABLE public.panda_notification_preferences (
    binding_id bigint NOT NULL,
    bot_id bigint NOT NULL,
    category text NOT NULL CHECK (category ~ '^[a-z][a-z0-9_]{0,63}$'),
    mode text NOT NULL DEFAULT 'off' CHECK (mode IN ('off','immediate','digest')),
    revision bigint NOT NULL DEFAULT 1 CHECK (revision>0),
    changed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (binding_id,bot_id,category),
    FOREIGN KEY (binding_id,bot_id)
        REFERENCES public.panda_notification_channels(binding_id,bot_id) ON DELETE CASCADE
);

COMMENT ON TABLE public.panda_notification_preferences IS
    'Independent explicit category preferences. Only trusted TOR actor APIs may mutate. Missing or off denies. Digest scheduling is not implemented here.';

CREATE INDEX panda_delivery_attempts_recent ON public.panda_delivery_attempts(handed_at,intent_id);

-- Called only from the future authenticated private service transaction after
-- fencing its credential. No user-supplied recipient, text or permission.
-- A grant is valid only after the caller commits this transaction.
-- This deliberately supports one synthetic Admin test purpose, never production
-- or ordinary business events. Existing Admin enrollment remains forbidden
-- until the separate step-up path is implemented.
CREATE FUNCTION public.panda_begin_admin_test_delivery(
    p_bot bigint,p_profile text,p_stage text,p_intent bigint,p_epoch bigint,p_revision bigint
) RETURNS TABLE(attempt bigint,destination bigint)
LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    candidate public.panda_delivery_intents%ROWTYPE;
    v_destination bigint;
    v_attempt bigint;
BEGIN
    IF p_profile IS DISTINCT FROM 'admin' OR p_stage IS DISTINCT FROM 'test'
       OR p_bot IS NULL OR p_intent IS NULL OR p_epoch IS NULL OR p_revision IS NULL THEN
        RETURN;
    END IF;
    SELECT i.* INTO candidate FROM public.panda_delivery_intents i
    WHERE i.id=p_intent AND i.bot_id=p_bot AND i.binding_revision=p_revision
      AND i.epoch=p_epoch AND i.status='leased' AND i.purpose='admin_test';
    IF NOT FOUND THEN RETURN; END IF;

    -- Reuse accounts::authority serialization and the F56 lock order.
    PERFORM pg_advisory_xact_lock(18001,1);
    PERFORM 1 FROM public.users u WHERE u.id=candidate.recipient_user_id
        AND u.account_state='active' FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;
    PERFORM 1 FROM public.account_roles r WHERE r.user_id=candidate.recipient_user_id
        AND r.role='administrator' AND r.is_active FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;

    -- The stream row serializes the small test budget across all recipients.
    PERFORM 1 FROM public.panda_poll_streams s WHERE s.bot_id=p_bot
        AND s.profile='admin' AND s.stage='test' AND s.enabled FOR UPDATE;
    IF NOT FOUND THEN RETURN; END IF;
    PERFORM 1 FROM public.panda_identity_bindings b WHERE b.id=p_revision
        AND b.stage='test' AND b.user_id=candidate.recipient_user_id
        AND b.revoked_at IS NULL FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;
    SELECT c.chat_id INTO v_destination FROM public.panda_bot_contacts c
    WHERE c.binding_id=p_revision AND c.bot_id=p_bot AND c.stage='test'
        AND c.status='available' AND c.chat_id=c.telegram_user_id FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;
    PERFORM 1 FROM public.panda_notification_channels c
    WHERE c.binding_id=p_revision AND c.bot_id=p_bot AND NOT c.paused FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;
    PERFORM 1 FROM public.panda_notification_preferences p
    WHERE p.binding_id=p_revision AND p.bot_id=p_bot AND p.category='admin_test'
        AND p.mode='immediate' FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;

    -- Lock the current source, not a stored copy of text. Never accept arbitrary
    -- payload, source type, recipient or an old outbox event.
    PERFORM 1 FROM public.outbox_events e WHERE e.id=candidate.event_id
        AND e.event_type='PandaAdminTestNotification' AND e.schema_version=1
        AND e.aggregate_kind='user' AND e.aggregate_id=candidate.recipient_user_id
        AND e.payload='{}'::jsonb AND e.dead_at IS NULL
        AND e.created_at>clock_timestamp()-interval '15 minutes'
        AND candidate.expires_at<=e.created_at+interval '15 minutes' FOR SHARE;
    IF NOT FOUND THEN RETURN; END IF;

    -- Provisional conservative test-only cap: one handoff per bot per minute.
    -- No retry or release of a handoff merely because a response was lost.
    IF EXISTS (
        SELECT 1 FROM public.panda_delivery_attempts a
        JOIN public.panda_delivery_intents i ON i.id=a.intent_id
        WHERE i.bot_id=p_bot AND a.handed_at>clock_timestamp()-interval '60 seconds'
    ) THEN RETURN; END IF;

    -- Recheck the exact reference under lock before the ledger transition.
    PERFORM 1 FROM public.panda_delivery_intents i WHERE i.id=p_intent
        AND i.bot_id=p_bot AND i.epoch=p_epoch AND i.binding_revision=p_revision
        AND i.recipient_user_id=candidate.recipient_user_id
        AND i.event_id=candidate.event_id AND i.purpose='admin_test'
        AND i.expires_at=candidate.expires_at AND i.status='leased' FOR UPDATE;
    IF NOT FOUND THEN RETURN; END IF;
    v_attempt := public.panda_mark_delivery_handoff(
        p_bot,p_profile,p_stage,p_intent,p_epoch,p_revision);
    IF v_attempt IS NOT NULL THEN
        RETURN QUERY SELECT v_attempt,v_destination;
    END IF;
END;
$$;
