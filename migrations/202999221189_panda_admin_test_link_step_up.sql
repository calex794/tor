-- F56: additive scope for a password-backed Admin test binding only.
ALTER TABLE sessions DROP CONSTRAINT sessions_step_up_proof_shape;
ALTER TABLE sessions ADD CONSTRAINT sessions_step_up_proof_shape CHECK (
    (
        step_up_proof_hash IS NULL AND step_up_scope IS NULL
        AND step_up_resource_id IS NULL AND step_up_revision IS NULL
        AND step_up_payload_digest IS NULL AND step_up_issued_at IS NULL
        AND step_up_expires_at IS NULL AND step_up_used_at IS NULL
    ) OR (
        step_up_proof_hash IS NOT NULL AND octet_length(step_up_proof_hash)=32
        AND step_up_scope IN (
            'finance.refund.approve.v1',
            'finance.refund.reject.v1',
            'book.owner.transfer.v1',
            'book.revenue.shares.v1',
            'finance.payout.post.v1',
            'storage.s3.connection.save.v1',
            'mail.postbox.profile.save.v1',
            'mail.launch.activate.v1',
            'storage.s3.generation.select.v1',
            'storage.s3.free.activate.v1',
            'panda.admin.link.test.v1'
        )
        AND step_up_resource_id>0 AND step_up_revision>0
        AND octet_length(step_up_payload_digest)=32
        AND step_up_issued_at IS NOT NULL
        AND step_up_expires_at>step_up_issued_at
        AND step_up_expires_at<=step_up_issued_at+INTERVAL '5 minutes'
        AND (step_up_used_at IS NULL OR step_up_used_at>=step_up_issued_at)
    )
);

-- A-owned F56. Keep the ordinary link functions unchanged: Admin and
-- privileged users remain forbidden there. No production or bot-origin grant.
CREATE FUNCTION public.panda_admin_test_live_session(p_user bigint,p_session uuid)
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(18001,1);
    PERFORM 1 FROM public.users u WHERE u.id=p_user AND u.account_state='active' FOR UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;
    PERFORM 1 FROM public.account_roles r WHERE r.user_id=p_user
        AND r.role='administrator' AND r.is_active FOR SHARE;
    IF NOT FOUND THEN RETURN false; END IF;
    PERFORM 1 FROM public.sessions s WHERE s.user_id=p_user AND s.session_id=p_session
        AND s.revoked_at IS NULL AND s.expires_at>clock_timestamp() FOR UPDATE;
    RETURN FOUND;
END;
$$;

CREATE FUNCTION public.panda_admin_test_web_actor(p_digest bytea)
RETURNS TABLE(actor bigint,session_id uuid) LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_session uuid;
BEGIN
    IF p_digest IS NULL OR octet_length(p_digest)<>32 THEN RETURN; END IF;
    SELECT s.user_id,s.session_id INTO v_user,v_session FROM public.sessions s
    WHERE s.token_hash=p_digest;
    IF NOT FOUND OR NOT public.panda_admin_test_live_session(v_user,v_session) THEN RETURN; END IF;
    PERFORM 1 FROM public.sessions s WHERE s.token_hash=p_digest
        AND s.user_id=v_user AND s.session_id=v_session;
    IF NOT FOUND THEN RETURN; END IF;
    RETURN QUERY SELECT v_user,v_session;
END;
$$;

CREATE FUNCTION public.panda_admin_test_bot_ready(p_bot bigint)
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
BEGIN
    PERFORM 1 FROM public.panda_poll_streams s WHERE s.bot_id=p_bot
        AND s.stage='test' AND s.profile='admin' AND s.enabled FOR SHARE;
    RETURN FOUND;
END;
$$;

-- Caller generates the high-entropy challenge and keeps only its digest.
-- Issuance is not permission, consent, or a confirmed binding.
CREATE FUNCTION public.panda_admin_test_issue_link(
    p_bot bigint,p_challenge bytea,p_session_digest bytea
) RETURNS uuid LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_session uuid;
    v_now timestamptz;
    v_id uuid;
BEGIN
    IF p_challenge IS NULL OR octet_length(p_challenge)<>32 THEN RETURN NULL; END IF;
    SELECT actor,session_id INTO v_user,v_session
    FROM public.panda_admin_test_web_actor(p_session_digest);
    IF NOT FOUND OR NOT public.panda_admin_test_bot_ready(p_bot) THEN RETURN NULL; END IF;
    v_now := clock_timestamp();
    IF EXISTS (SELECT 1 FROM public.panda_link_challenges c
        WHERE c.stage='test' AND c.user_id=v_user AND c.direction='web'
          AND c.issued_at>v_now-interval '30 seconds') THEN RETURN NULL; END IF;
    UPDATE public.panda_link_challenges c SET cancelled_at=v_now
    WHERE c.stage='test' AND c.direction='web' AND c.user_id=v_user
      AND c.cancelled_at IS NULL AND c.consumed_at IS NULL;
    INSERT INTO public.panda_link_challenges
        (challenge_sha256,bot_id,stage,direction,user_id,web_session_id,issued_at,expires_at)
    VALUES(p_challenge,p_bot,'test','web',v_user,v_session,v_now,v_now+interval '10 minutes')
    ON CONFLICT (challenge_sha256) DO NOTHING RETURNING id INTO v_id;
    RETURN v_id;
END;
$$;

-- Trusted caller must derive the bot and actor from the authenticated durable
-- private Telegram event. The first candidate cannot be replaced by replay.
CREATE FUNCTION public.panda_admin_test_attach_link(
    p_bot bigint,p_challenge bytea,p_telegram bigint,p_chat bigint
) RETURNS uuid LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    c public.panda_link_challenges%ROWTYPE;
    v_id uuid;
BEGIN
    IF p_challenge IS NULL OR octet_length(p_challenge)<>32 OR p_telegram IS NULL
       OR p_telegram NOT BETWEEN 1 AND 9007199254740991
       OR p_chat IS DISTINCT FROM p_telegram THEN RETURN NULL; END IF;
    SELECT * INTO c FROM public.panda_link_challenges q
    WHERE q.bot_id=p_bot AND q.stage='test' AND q.direction='web'
      AND q.challenge_sha256=p_challenge;
    IF NOT FOUND OR NOT public.panda_admin_test_live_session(c.user_id,c.web_session_id)
       OR NOT public.panda_admin_test_bot_ready(p_bot) THEN RETURN NULL; END IF;
    UPDATE public.panda_link_challenges q SET telegram_user_id=p_telegram
    WHERE q.id=c.id AND q.bot_id=p_bot AND q.stage='test' AND q.direction='web'
      AND q.user_id=c.user_id AND q.web_session_id=c.web_session_id
      AND q.cancelled_at IS NULL AND q.consumed_at IS NULL AND q.expires_at>clock_timestamp()
      AND (q.telegram_user_id IS NULL OR q.telegram_user_id=p_telegram)
    RETURNING q.id INTO v_id;
    RETURN v_id;
END;
$$;

-- Explicit second Telegram action, not URL opening or candidate attachment.
CREATE FUNCTION public.panda_admin_test_confirm_bot(
    p_id uuid,p_bot bigint,p_telegram bigint,p_chat bigint
) RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    c public.panda_link_challenges%ROWTYPE;
BEGIN
    IF p_telegram IS NULL OR p_telegram NOT BETWEEN 1 AND 9007199254740991
       OR p_chat IS DISTINCT FROM p_telegram THEN RETURN false; END IF;
    SELECT * INTO c FROM public.panda_link_challenges q WHERE q.id=p_id
      AND q.bot_id=p_bot AND q.stage='test' AND q.direction='web'
      AND q.telegram_user_id=p_telegram;
    IF NOT FOUND OR NOT public.panda_admin_test_live_session(c.user_id,c.web_session_id)
       OR NOT public.panda_admin_test_bot_ready(p_bot) THEN RETURN false; END IF;
    UPDATE public.panda_link_challenges q
    SET bot_confirmed_at=coalesce(q.bot_confirmed_at,clock_timestamp())
    WHERE q.id=p_id AND q.bot_id=p_bot AND q.stage='test' AND q.direction='web'
      AND q.user_id=c.user_id AND q.web_session_id=c.web_session_id
      AND q.telegram_user_id=p_telegram AND q.cancelled_at IS NULL
      AND q.consumed_at IS NULL AND q.expires_at>clock_timestamp();
    RETURN FOUND;
END;
$$;

-- Exact intent returned only to the same live administrator/browser.
-- UUIDs and positive numeric components have unambiguous canonical encoding.
-- Both proof issuance and finalization use this single digest definition.
CREATE FUNCTION public.panda_admin_test_link_review(
    p_id uuid,p_bot bigint,p_session_digest bytea
) RETURNS TABLE(actor bigint,telegram_user_id bigint,intent_digest bytea)
LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_session uuid;
    c public.panda_link_challenges%ROWTYPE;
BEGIN
    SELECT a.actor,a.session_id INTO v_user,v_session
    FROM public.panda_admin_test_web_actor(p_session_digest) a;
    IF NOT FOUND OR NOT public.panda_admin_test_bot_ready(p_bot) THEN RETURN; END IF;
    SELECT * INTO c FROM public.panda_link_challenges q
    WHERE q.id=p_id AND q.bot_id=p_bot AND q.stage='test' AND q.direction='web'
      AND q.user_id=v_user AND q.web_session_id=v_session
      AND q.telegram_user_id IS NOT NULL AND q.bot_confirmed_at IS NOT NULL
      AND q.cancelled_at IS NULL AND q.consumed_at IS NULL AND q.expires_at>clock_timestamp()
    FOR UPDATE;
    IF NOT FOUND THEN RETURN; END IF;
    RETURN QUERY SELECT v_user,c.telegram_user_id,
        sha256(convert_to(format('tor/panda/admin-link/test/v1:%s:%s:%s:%s:%s',
            c.id,c.bot_id,c.user_id,c.web_session_id,c.telegram_user_id),'UTF8'));
END;
$$;

-- Final web POST (future CSRF-protected adapter): consume the existing A
-- password proof and write the shared binding/contact in one transaction.
-- No role, login session, notification preference or production binding created.
CREATE FUNCTION public.panda_admin_test_confirm_web(
    p_id uuid,p_bot bigint,p_session_digest bytea,p_proof_digest bytea,p_expected_telegram bigint
) RETURNS bigint LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_telegram bigint;
    v_intent bytea;
    v_binding bigint;
    v_now timestamptz;
BEGIN
    IF p_proof_digest IS NULL OR octet_length(p_proof_digest)<>32
       OR p_expected_telegram IS NULL THEN RETURN NULL; END IF;
    SELECT actor,telegram_user_id,intent_digest INTO v_user,v_telegram,v_intent
    FROM public.panda_admin_test_link_review(p_id,p_bot,p_session_digest);
    IF NOT FOUND OR v_telegram IS DISTINCT FROM p_expected_telegram THEN RETURN NULL; END IF;
    v_now := clock_timestamp();
    UPDATE public.sessions s SET step_up_used_at=v_now
    WHERE s.user_id=v_user AND s.token_hash=p_session_digest
      AND s.revoked_at IS NULL AND s.expires_at>v_now
      AND s.step_up_proof_hash=p_proof_digest AND s.step_up_scope='panda.admin.link.test.v1'
      AND s.step_up_resource_id=p_bot AND s.step_up_revision=v_telegram
      AND s.step_up_payload_digest=v_intent AND s.step_up_used_at IS NULL
      AND s.step_up_issued_at<=v_now AND s.step_up_expires_at>v_now;
    IF NOT FOUND THEN RETURN NULL; END IF;

    INSERT INTO public.panda_identity_bindings(stage,user_id,telegram_user_id)
    VALUES('test',v_user,v_telegram) ON CONFLICT DO NOTHING RETURNING id INTO v_binding;
    IF v_binding IS NULL THEN
        SELECT b.id INTO v_binding FROM public.panda_identity_bindings b
        WHERE b.stage='test' AND b.user_id=v_user AND b.telegram_user_id=v_telegram
          AND b.revoked_at IS NULL FOR UPDATE;
    END IF;
    IF v_binding IS NULL THEN
        -- Do not overwrite another account. Spend proof and cancel the challenge.
        UPDATE public.panda_link_challenges SET cancelled_at=v_now WHERE id=p_id;
        RETURN NULL;
    END IF;
    INSERT INTO public.panda_bot_contacts(binding_id,bot_id,stage,telegram_user_id,chat_id,status)
    VALUES(v_binding,p_bot,'test',v_telegram,v_telegram,'available')
    ON CONFLICT (binding_id,bot_id) DO UPDATE SET status='available',observed_at=v_now;
    UPDATE public.panda_link_challenges SET web_confirmed_at=v_now,
        consumed_at=v_now,binding_id=v_binding WHERE id=p_id;
    RETURN v_binding;
END;
$$;
