-- I/G PROMO-CHANNEL-001/002, CORE-008. Additive private registry and
-- one atomic consumer for restrictive bot-membership invalidations.
-- No seed, activation, grants, producer, public API or runtime enablement.
ALTER TABLE public.panda_poll_streams ADD UNIQUE (bot_id,profile,stage);

CREATE TABLE public.panda_community_connections (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    bot_id bigint NOT NULL,
    profile text NOT NULL DEFAULT 'promo' CHECK (profile='promo'),
    stage text NOT NULL,
    chat_id bigint NOT NULL CHECK (chat_id BETWEEN -9007199254740991 AND -1),
    owner_binding_id bigint NOT NULL,
    owner_telegram_id bigint NOT NULL,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision>0),
    state text NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending','verified','suspended','disconnected')),
    verified_until timestamptz,
    guard_desired boolean NOT NULL DEFAULT false,
    showcase_desired boolean NOT NULL DEFAULT false,
    autopost_desired boolean NOT NULL DEFAULT false,
    directory_desired boolean NOT NULL DEFAULT false,
    last_membership_update_id bigint CHECK (last_membership_update_id>=0),
    invalidated_at timestamptz,
    FOREIGN KEY (bot_id,profile,stage)
        REFERENCES public.panda_poll_streams(bot_id,profile,stage) ON DELETE RESTRICT,
    FOREIGN KEY (owner_binding_id,stage,owner_telegram_id)
        REFERENCES public.panda_identity_bindings(id,stage,telegram_user_id) ON DELETE CASCADE,
    UNIQUE (stage,chat_id),
    CHECK ((state='verified')=(verified_until IS NOT NULL))
);
COMMENT ON TABLE public.panda_community_connections IS
    'Canonical private registry foundation. Desired flags and verification state are not delivery or moderation authority. Enrollment/reverification must validate active binding, session, and live rights.';

-- Only trusted TOR code after authenticated decryption and classification.
-- Scope, principal and exact encrypted row are rechecked under lock.
-- A stale reader cannot finish a replaced row. No generic acknowledgement
-- of messages/polls/business events; no external action in this transaction.
CREATE FUNCTION public.panda_finish_promo_event(
    p_bot bigint,p_stage text,p_update bigint,p_envelope bytea,
    p_kind text,p_chat bigint
) RETURNS text LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_result text;
BEGIN
    IF p_update IS NULL OR p_update<0 OR p_envelope IS NULL
       OR p_kind IS NULL OR p_kind NOT IN ('diagnostic','membership')
       OR (p_kind='diagnostic' AND p_chat IS NOT NULL)
       OR (p_kind='membership' AND
           (p_chat IS NULL OR p_chat NOT BETWEEN -9007199254740991 AND -1)) THEN
        RAISE EXCEPTION 'invalid promo event' USING ERRCODE='22023';
    END IF;
    -- Match intake lock order: principal first, then stream. Revocation
    -- and disabling the stream serialize with consumption.
    PERFORM 1 FROM public.panda_service_principals p
    WHERE p.bot_id=p_bot AND p.enabled FOR SHARE;
    IF NOT FOUND THEN RETURN NULL; END IF;
    PERFORM 1 FROM public.panda_poll_streams s
    WHERE s.bot_id=p_bot AND s.stage=p_stage AND s.profile='promo'
      AND s.enabled FOR SHARE;
    IF NOT FOUND THEN RETURN NULL; END IF;
    PERFORM 1 FROM public.panda_inbox i
    WHERE i.bot_id=p_bot AND i.update_id=p_update AND i.envelope=p_envelope
    FOR UPDATE;
    IF NOT FOUND THEN RETURN NULL; END IF;

    IF p_kind='membership' THEN
        -- Any change invalidates prior verification, including promotions.
        -- Do not create a connection, enable modules, change the owner or
        -- infer a new grant. Pending enrollment must observe the revision.
        UPDATE public.panda_community_connections c
        SET revision=c.revision+1,
            state=CASE WHEN c.state='pending' THEN 'pending' ELSE 'suspended' END,
            verified_until=NULL,
            last_membership_update_id=p_update,
            invalidated_at=clock_timestamp()
        WHERE c.bot_id=p_bot AND c.stage=p_stage AND c.chat_id=p_chat
          AND c.state<>'disconnected'
          AND (c.last_membership_update_id IS NULL OR c.last_membership_update_id<p_update);
        v_result := CASE WHEN FOUND THEN 'invalidated' ELSE 'ignored' END;
    ELSE
        v_result := 'diagnostic';
    END IF;
    DELETE FROM public.panda_inbox i
    WHERE i.bot_id=p_bot AND i.update_id=p_update;
    RETURN v_result;
END;
$$;
