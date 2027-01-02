-- I/A F56: shared identity, independent bot contacts, two-sided proof.
-- Adapt account_email_ownership challenge digest + live account/session locks.
-- No live HTTP endpoint, login session, role, or notification grant.
ALTER TABLE public.panda_poll_streams ADD UNIQUE (bot_id,stage);

CREATE TABLE public.panda_identity_bindings (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    stage text NOT NULL CHECK (stage IN ('test','production')),
    user_id bigint NOT NULL REFERENCES public.users(id) ON DELETE CASCADE,
    telegram_user_id bigint NOT NULL CHECK (telegram_user_id BETWEEN 1 AND 9007199254740991),
    linked_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    revoked_at timestamptz,
    UNIQUE (id,stage,telegram_user_id)
);
-- id is the non-reused binding revision; re-linking never revives old work.
CREATE UNIQUE INDEX panda_identity_user_active ON public.panda_identity_bindings(stage,user_id)
    WHERE revoked_at IS NULL;
CREATE UNIQUE INDEX panda_identity_telegram_active ON public.panda_identity_bindings(stage,telegram_user_id)
    WHERE revoked_at IS NULL;

CREATE TABLE public.panda_bot_contacts (
    binding_id bigint NOT NULL,
    bot_id bigint NOT NULL,
    stage text NOT NULL,
    telegram_user_id bigint NOT NULL,
    chat_id bigint NOT NULL CHECK (chat_id=telegram_user_id),
    status text NOT NULL CHECK (status IN ('available','unknown','blocked','revoked')),
    observed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (binding_id,bot_id),
    FOREIGN KEY (binding_id,stage,telegram_user_id)
        REFERENCES public.panda_identity_bindings(id,stage,telegram_user_id) ON DELETE CASCADE,
    FOREIGN KEY (bot_id,stage) REFERENCES public.panda_poll_streams(bot_id,stage)
);
COMMENT ON TABLE public.panda_bot_contacts IS
    'Confirmed private contact is not notification consent or account authority.';

CREATE TABLE public.panda_link_challenges (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    challenge_sha256 bytea NOT NULL UNIQUE CHECK (octet_length(challenge_sha256)=32),
    bot_id bigint NOT NULL,
    stage text NOT NULL,
    direction text NOT NULL CHECK (direction IN ('web','bot')),
    user_id bigint REFERENCES public.users(id) ON DELETE CASCADE,
    web_session_id uuid,
    telegram_user_id bigint CHECK (telegram_user_id BETWEEN 1 AND 9007199254740991),
    issued_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    web_confirmed_at timestamptz,
    bot_confirmed_at timestamptz,
    cancelled_at timestamptz,
    consumed_at timestamptz,
    binding_id bigint REFERENCES public.panda_identity_bindings(id) ON DELETE CASCADE,
    FOREIGN KEY (bot_id,stage) REFERENCES public.panda_poll_streams(bot_id,stage),
    CHECK ((user_id IS NULL)=(web_session_id IS NULL)),
    CHECK ((direction='web' AND user_id IS NOT NULL)
        OR (direction='bot' AND telegram_user_id IS NOT NULL)),
    CHECK (expires_at>issued_at AND expires_at<=issued_at+interval '10 minutes'),
    CHECK (web_confirmed_at IS NULL OR (user_id IS NOT NULL AND telegram_user_id IS NOT NULL)),
    CHECK (bot_confirmed_at IS NULL OR (user_id IS NOT NULL AND telegram_user_id IS NOT NULL)),
    CHECK (cancelled_at IS NULL OR consumed_at IS NULL),
    CHECK ((binding_id IS NULL)=(consumed_at IS NULL)),
    CHECK (consumed_at IS NULL OR (web_confirmed_at IS NOT NULL AND bot_confirmed_at IS NOT NULL))
);
CREATE INDEX panda_link_web_issue ON public.panda_link_challenges(stage,user_id,issued_at DESC)
    WHERE direction='web';
CREATE INDEX panda_link_bot_issue ON public.panda_link_challenges(stage,telegram_user_id,issued_at DESC)
    WHERE direction='bot';
CREATE INDEX panda_link_pending_user ON public.panda_link_challenges(stage,user_id)
    WHERE cancelled_at IS NULL AND consumed_at IS NULL;
CREATE INDEX panda_link_pending_telegram ON public.panda_link_challenges(stage,telegram_user_id)
    WHERE cancelled_at IS NULL AND consumed_at IS NULL;

-- Only trusted TOR code may call these primitives. The future web adapter
-- supplies the active session digest after CSRF; the private bot adapter
-- supplies an authenticated principal and verified private-message actor.
-- Until step-up is wired, refuse privileged links and Admin bot enrollment.
CREATE FUNCTION public.panda_identity_live_session(p_user bigint,p_session uuid)
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
BEGIN
    -- Same serialization as accounts::authority role changes; then the
    -- account -> session lock order from email ownership and session revoke.
    PERFORM pg_advisory_xact_lock(18001,1);
    PERFORM 1 FROM public.users u WHERE u.id=p_user AND u.account_state='active' FOR UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;
    IF EXISTS (SELECT 1 FROM public.account_roles r WHERE r.user_id=p_user
        AND r.role IN ('administrator','moderator') AND r.is_active) THEN
        RETURN false;
    END IF;
    PERFORM 1 FROM public.sessions s WHERE s.user_id=p_user AND s.session_id=p_session
        AND s.revoked_at IS NULL AND s.expires_at>clock_timestamp() FOR UPDATE;
    RETURN FOUND;
END;
$$;

CREATE FUNCTION public.panda_identity_web_actor(p_digest bytea)
RETURNS TABLE(actor bigint,session_id uuid) LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_session uuid;
BEGIN
    IF p_digest IS NULL OR octet_length(p_digest)<>32 THEN RETURN; END IF;
    SELECT s.user_id,s.session_id INTO v_user,v_session
    FROM public.sessions s WHERE s.token_hash=p_digest;
    IF NOT FOUND OR NOT public.panda_identity_live_session(v_user,v_session) THEN RETURN; END IF;
    -- The session is locked; recheck the exact credential, not only its ID.
    PERFORM 1 FROM public.sessions s WHERE s.token_hash=p_digest
        AND s.user_id=v_user AND s.session_id=v_session;
    IF NOT FOUND THEN RETURN; END IF;
    RETURN QUERY SELECT v_user,v_session;
END;
$$;

CREATE FUNCTION public.panda_identity_bot_ready(p_bot bigint,p_stage text)
RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
BEGIN
    PERFORM 1 FROM public.panda_poll_streams s WHERE s.bot_id=p_bot AND s.stage=p_stage
        AND s.profile IN ('tor','promo') AND s.enabled FOR SHARE;
    RETURN FOUND;
END;
$$;

-- Exactly one initiator: active web session OR verified private Telegram
-- actor. The caller generates 32 random bytes, sends only their digest here,
-- and must not expose the database ID as a credential. One issuance per
-- origin per 30s; new issuance cancels unfinished same-origin challenges.
CREATE FUNCTION public.panda_issue_link(
    p_bot bigint,p_stage text,p_digest bytea,p_session_digest bytea,
    p_telegram bigint,p_chat bigint
) RETURNS uuid LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_session uuid;
    v_direction text;
    v_now timestamptz := clock_timestamp();
    v_id uuid;
BEGIN
    IF p_digest IS NULL OR octet_length(p_digest)<>32 THEN RETURN NULL; END IF;
    IF p_session_digest IS NOT NULL AND p_telegram IS NULL AND p_chat IS NULL THEN
        SELECT actor,session_id INTO v_user,v_session FROM public.panda_identity_web_actor(p_session_digest);
        IF NOT FOUND THEN RETURN NULL; END IF;
        v_direction := 'web';
    ELSIF p_session_digest IS NULL AND p_telegram BETWEEN 1 AND 9007199254740991
        AND p_chat=p_telegram THEN
        v_direction := 'bot';
        PERFORM pg_advisory_xact_lock(hashtextextended('panda-link:'||p_stage||':'||p_telegram,0));
    ELSE
        RETURN NULL;
    END IF;
    IF NOT public.panda_identity_bot_ready(p_bot,p_stage) THEN RETURN NULL; END IF;
    IF EXISTS (SELECT 1 FROM public.panda_link_challenges c
        WHERE c.stage=p_stage AND c.direction=v_direction
          AND ((v_direction='web' AND c.user_id=v_user)
            OR (v_direction='bot' AND c.telegram_user_id=p_telegram))
          AND c.issued_at>v_now-interval '30 seconds') THEN RETURN NULL; END IF;
    UPDATE public.panda_link_challenges c SET cancelled_at=v_now
    WHERE c.stage=p_stage AND c.direction=v_direction
      AND c.cancelled_at IS NULL AND c.consumed_at IS NULL
      AND ((v_direction='web' AND c.user_id=v_user)
        OR (v_direction='bot' AND c.telegram_user_id=p_telegram));
    INSERT INTO public.panda_link_challenges
        (challenge_sha256,bot_id,stage,direction,user_id,web_session_id,telegram_user_id,issued_at,expires_at)
    VALUES(p_digest,p_bot,p_stage,v_direction,v_user,v_session,p_telegram,v_now,v_now+interval '10 minutes')
    ON CONFLICT (challenge_sha256) DO NOTHING RETURNING id INTO v_id;
    RETURN v_id;
END;
$$;

-- Explicit POST / bot action only, never URL preview. This attaches the
-- missing candidate, not confirmation; the first observed pair is immutable.
CREATE FUNCTION public.panda_attach_link(
    p_bot bigint,p_stage text,p_digest bytea,p_session_digest bytea,
    p_telegram bigint,p_chat bigint
) RETURNS uuid LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_session uuid;
    v_id uuid;
BEGIN
    IF p_digest IS NULL OR octet_length(p_digest)<>32 THEN RETURN NULL; END IF;
    IF p_session_digest IS NOT NULL AND p_telegram IS NULL AND p_chat IS NULL THEN
        SELECT actor,session_id INTO v_user,v_session FROM public.panda_identity_web_actor(p_session_digest);
        IF NOT FOUND OR NOT public.panda_identity_bot_ready(p_bot,p_stage) THEN RETURN NULL; END IF;
        UPDATE public.panda_link_challenges c SET user_id=v_user,web_session_id=v_session
        WHERE c.bot_id=p_bot AND c.stage=p_stage AND c.challenge_sha256=p_digest AND c.direction='bot'
          AND c.cancelled_at IS NULL AND c.consumed_at IS NULL AND c.expires_at>clock_timestamp()
          AND (c.user_id IS NULL OR (c.user_id=v_user AND c.web_session_id=v_session))
        RETURNING c.id INTO v_id;
    ELSIF p_session_digest IS NULL AND p_telegram BETWEEN 1 AND 9007199254740991
        AND p_chat=p_telegram THEN
        IF NOT public.panda_identity_bot_ready(p_bot,p_stage) THEN RETURN NULL; END IF;
        UPDATE public.panda_link_challenges c SET telegram_user_id=p_telegram
        WHERE c.bot_id=p_bot AND c.stage=p_stage AND c.challenge_sha256=p_digest AND c.direction='web'
          AND c.cancelled_at IS NULL AND c.consumed_at IS NULL AND c.expires_at>clock_timestamp()
          AND (c.telegram_user_id IS NULL OR c.telegram_user_id=p_telegram)
        RETURNING c.id INTO v_id;
    END IF;
    RETURN v_id;
END;
$$;

-- Exact pair and original browser session must survive both confirmations.
-- web-origin: Telegram confirms first, web POST commits.
-- bot-origin: web POST confirms first, original Telegram actor commits.
-- NULL = denied, 0 = first side confirmed, positive = binding revision.
-- The final confirmation and binding/contact insert are one transaction.
CREATE FUNCTION public.panda_confirm_link(
    p_id uuid,p_bot bigint,p_stage text,p_session_digest bytea,
    p_telegram bigint,p_chat bigint
) RETURNS bigint LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    c public.panda_link_challenges%ROWTYPE;
    v_user bigint;
    v_session uuid;
    v_web boolean;
    v_binding bigint;
    v_now timestamptz;
BEGIN
    SELECT * INTO c FROM public.panda_link_challenges WHERE id=p_id;
    IF NOT FOUND OR c.bot_id<>p_bot OR c.stage<>p_stage OR c.user_id IS NULL
        OR c.telegram_user_id IS NULL THEN RETURN NULL; END IF;
    IF p_session_digest IS NOT NULL AND p_telegram IS NULL AND p_chat IS NULL THEN
        SELECT actor,session_id INTO v_user,v_session FROM public.panda_identity_web_actor(p_session_digest);
        IF NOT FOUND OR v_user<>c.user_id OR v_session<>c.web_session_id THEN RETURN NULL; END IF;
        v_web := true;
    ELSIF p_session_digest IS NULL AND p_telegram=c.telegram_user_id AND p_chat=p_telegram THEN
        IF NOT public.panda_identity_live_session(c.user_id,c.web_session_id) THEN RETURN NULL; END IF;
        v_user := c.user_id;
        v_session := c.web_session_id;
        v_web := false;
    ELSE
        RETURN NULL;
    END IF;
    IF NOT public.panda_identity_bot_ready(p_bot,p_stage) THEN RETURN NULL; END IF;
    SELECT * INTO c FROM public.panda_link_challenges WHERE id=p_id FOR UPDATE;
    v_now := clock_timestamp();
    IF NOT FOUND OR c.bot_id<>p_bot OR c.stage<>p_stage OR c.user_id<>v_user
        OR c.web_session_id<>v_session OR c.cancelled_at IS NOT NULL OR c.consumed_at IS NOT NULL
        OR c.expires_at<=v_now OR (NOT v_web AND c.telegram_user_id<>p_telegram) THEN
        RETURN NULL;
    END IF;
    IF v_web THEN
        IF c.direction='web' AND c.bot_confirmed_at IS NULL THEN RETURN NULL; END IF;
        UPDATE public.panda_link_challenges SET web_confirmed_at=coalesce(web_confirmed_at,v_now)
        WHERE id=p_id;
        IF c.direction='bot' THEN RETURN 0; END IF;
    ELSE
        IF c.direction='bot' AND c.web_confirmed_at IS NULL THEN RETURN NULL; END IF;
        UPDATE public.panda_link_challenges SET bot_confirmed_at=coalesce(bot_confirmed_at,v_now)
        WHERE id=p_id;
        IF c.direction='web' THEN RETURN 0; END IF;
    END IF;

    -- An identity replacement must originate on the TOR website. Reusing the
    -- same identity for an explicitly confirmed second contact is not a change.
    IF c.direction='bot' AND EXISTS (
        SELECT 1 FROM (
            SELECT b.telegram_user_id FROM public.panda_identity_bindings b
            WHERE b.stage=p_stage AND b.user_id=c.user_id ORDER BY b.id DESC LIMIT 1
        ) previous WHERE previous.telegram_user_id<>c.telegram_user_id
    ) THEN
        UPDATE public.panda_link_challenges SET cancelled_at=v_now WHERE id=p_id;
        RETURN NULL;
    END IF;
    -- Unique active indexes arbitrate concurrent users and Telegram actors.
    -- Do not overwrite any occupied account. Existing exact pair may enroll
    -- only this explicitly confirmed additional bot contact.
    INSERT INTO public.panda_identity_bindings(stage,user_id,telegram_user_id)
    VALUES(p_stage,c.user_id,c.telegram_user_id) ON CONFLICT DO NOTHING RETURNING id INTO v_binding;
    IF v_binding IS NULL THEN
        SELECT b.id INTO v_binding FROM public.panda_identity_bindings b
        WHERE b.stage=p_stage AND b.user_id=c.user_id AND b.telegram_user_id=c.telegram_user_id
          AND b.revoked_at IS NULL FOR UPDATE;
    END IF;
    IF v_binding IS NULL THEN
        UPDATE public.panda_link_challenges SET cancelled_at=v_now WHERE id=p_id;
        RETURN NULL;
    END IF;
    INSERT INTO public.panda_bot_contacts(binding_id,bot_id,stage,telegram_user_id,chat_id,status)
    VALUES(v_binding,p_bot,p_stage,c.telegram_user_id,c.telegram_user_id,'available')
    ON CONFLICT (binding_id,bot_id) DO UPDATE SET status='available',observed_at=v_now;
    UPDATE public.panda_link_challenges SET consumed_at=v_now,binding_id=v_binding WHERE id=p_id;
    RETURN v_binding;
END;
$$;

-- Revoke by the active owner session OR by an already confirmed contact
-- of the exact bound Telegram actor. Neither creates authority or logs in.
-- In-flight/unknown attempts are evidence, not automatically cancelled.
CREATE FUNCTION public.panda_revoke_link(
    p_stage text,p_session_digest bytea,p_bot bigint,p_telegram bigint,p_chat bigint
) RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_user bigint;
    v_binding bigint;
    v_telegram bigint;
    v_now timestamptz;
BEGIN
    IF p_session_digest IS NOT NULL AND p_bot IS NULL AND p_telegram IS NULL AND p_chat IS NULL THEN
        SELECT actor INTO v_user FROM public.panda_identity_web_actor(p_session_digest);
        IF NOT FOUND THEN RETURN false; END IF;
    ELSIF p_session_digest IS NULL AND p_bot IS NOT NULL AND p_telegram BETWEEN 1 AND 9007199254740991
        AND p_chat=p_telegram THEN
        SELECT b.user_id INTO v_user FROM public.panda_identity_bindings b
        JOIN public.panda_bot_contacts c ON c.binding_id=b.id
        WHERE b.stage=p_stage AND b.telegram_user_id=p_telegram AND b.revoked_at IS NULL
          AND c.bot_id=p_bot AND c.status='available';
        IF NOT FOUND THEN RETURN false; END IF;
        PERFORM 1 FROM public.users u WHERE u.id=v_user AND u.account_state='active' FOR UPDATE;
        IF NOT FOUND OR NOT public.panda_identity_bot_ready(p_bot,p_stage) THEN RETURN false; END IF;
    ELSE
        RETURN false;
    END IF;
    SELECT b.id,b.telegram_user_id INTO v_binding,v_telegram FROM public.panda_identity_bindings b
    WHERE b.user_id=v_user AND b.stage=p_stage AND b.revoked_at IS NULL
      AND (p_session_digest IS NOT NULL OR (b.telegram_user_id=p_telegram AND EXISTS (
          SELECT 1 FROM public.panda_bot_contacts c WHERE c.binding_id=b.id
              AND c.bot_id=p_bot AND c.status='available')))
    FOR UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;
    v_now := clock_timestamp();
    UPDATE public.panda_identity_bindings SET revoked_at=v_now WHERE id=v_binding;
    UPDATE public.panda_bot_contacts SET status='revoked',observed_at=v_now WHERE binding_id=v_binding;
    UPDATE public.panda_link_challenges c SET cancelled_at=v_now
    WHERE c.stage=p_stage AND c.cancelled_at IS NULL AND c.consumed_at IS NULL
      AND (c.user_id=v_user OR c.telegram_user_id=v_telegram);
    UPDATE public.panda_delivery_intents i SET status='cancelled',lease_until=NULL,finished_at=v_now
    WHERE i.recipient_user_id=v_user AND i.binding_revision=v_binding
      AND i.status IN ('pending','deferred','leased')
      AND EXISTS (SELECT 1 FROM public.panda_poll_streams s WHERE s.bot_id=i.bot_id AND s.stage=p_stage);
    RETURN true;
END;
$$;
