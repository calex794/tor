-- I/G / CORE-003. Reference-only durable external delivery ledger.
-- Adapt G-06/G-07 fenced claims and mail reservation/uncertain outcome.
-- No producer, public API, live sender or authorization grant is installed.
CREATE TABLE public.panda_delivery_intents (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    bot_id bigint NOT NULL REFERENCES public.panda_poll_streams(bot_id) ON DELETE RESTRICT,
    event_id uuid NOT NULL,
    purpose text NOT NULL CHECK (purpose ~ '^[a-z][a-z0-9_]{0,63}$'),
    recipient_user_id bigint NOT NULL CHECK (recipient_user_id > 0),
    binding_revision bigint NOT NULL CHECK (binding_revision > 0),
    priority smallint NOT NULL CHECK (priority BETWEEN 0 AND 3),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    due_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL CHECK (expires_at > due_at OR status <> 'pending'),
    status text NOT NULL DEFAULT 'pending' CHECK (status IN
        ('pending','leased','handoff','deferred','sent','blocked','moved',
         'rejected','unknown','cancelled','dead')),
    epoch bigint NOT NULL DEFAULT 0 CHECK (epoch >= 0),
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 12),
    lease_until timestamptz,
    finished_at timestamptz,
    UNIQUE (bot_id,event_id,purpose,recipient_user_id),
    CHECK ((status IN ('leased','handoff')) = (lease_until IS NOT NULL)),
    CHECK ((status IN ('sent','blocked','moved','rejected','unknown','cancelled','dead'))
        = (finished_at IS NOT NULL)),
    CHECK (attempts::bigint <= epoch)
);
COMMENT ON COLUMN public.panda_delivery_intents.event_id IS
    'Reference to existing TOR event; no FK that could pin retention. Missing source must cancel before handoff.';
CREATE INDEX panda_delivery_due ON public.panda_delivery_intents(bot_id,due_at,priority DESC,id)
    WHERE status IN ('pending','deferred','leased');
CREATE INDEX panda_delivery_reap ON public.panda_delivery_intents(bot_id,lease_until,id)
    WHERE status='handoff';
CREATE INDEX panda_delivery_expiry ON public.panda_delivery_intents(bot_id,expires_at,id)
    WHERE status IN ('pending','deferred','leased');

CREATE TABLE public.panda_delivery_attempts (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    intent_id bigint NOT NULL REFERENCES public.panda_delivery_intents(id) ON DELETE RESTRICT,
    epoch bigint NOT NULL CHECK (epoch > 0),
    handed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    outcome text CHECK (outcome IN ('sent','rate_limited','blocked','moved','rejected','unknown')),
    recorded_at timestamptz,
    message_id bigint CHECK (message_id > 0),
    retry_after_s bigint CHECK (retry_after_s > 0),
    UNIQUE (intent_id,epoch),
    CHECK ((outcome IS NULL) = (recorded_at IS NULL)),
    CHECK ((outcome IS NOT DISTINCT FROM 'sent') = (message_id IS NOT NULL)),
    CHECK ((outcome IS NOT DISTINCT FROM 'rate_limited') = (retry_after_s IS NOT NULL))
);

-- Trusted TOR stager only: invoke in the same transaction as the local
-- consumer's reference staging. No Telegram payload or destination accepted.
-- Binding/consent validation remains a server-owned prerequisite, not this
-- deduplication primitive. A repeated event never replaces its first intent.
CREATE FUNCTION public.panda_stage_delivery(
    p_bot bigint, p_event uuid, p_purpose text, p_user bigint, p_revision bigint,
    p_priority smallint, p_due timestamptz, p_expires timestamptz
) RETURNS bigint LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_id bigint;
BEGIN
    SELECT i.id INTO v_id FROM public.panda_delivery_intents i
    WHERE i.bot_id=p_bot AND i.event_id=p_event AND i.purpose=p_purpose
      AND i.recipient_user_id=p_user;
    IF FOUND THEN RETURN v_id; END IF;
    INSERT INTO public.panda_delivery_intents
        (bot_id,event_id,purpose,recipient_user_id,binding_revision,priority,due_at,expires_at)
    SELECT p_bot,p_event,p_purpose,p_user,p_revision,p_priority,p_due,p_expires
    WHERE EXISTS (SELECT 1 FROM public.panda_poll_streams s WHERE s.bot_id=p_bot)
      AND EXISTS (SELECT 1 FROM public.outbox_events e WHERE e.id=p_event)
      AND p_expires>p_due AND p_expires>clock_timestamp()
    ON CONFLICT (bot_id,event_id,purpose,recipient_user_id) DO NOTHING
    RETURNING id INTO v_id;
    IF v_id IS NULL THEN
        SELECT i.id INTO v_id FROM public.panda_delivery_intents i
        WHERE i.bot_id=p_bot AND i.event_id=p_event AND i.purpose=p_purpose
          AND i.recipient_user_id=p_user;
    END IF;
    RETURN v_id;
END;
$$;

-- Bounded reaper. An expired pre-handoff lease may be reclaimed; an expired
-- post-handoff lease becomes UNKNOWN, never another send. Preserve attempt.
CREATE FUNCTION public.panda_reap_delivery(p_bot bigint)
RETURNS bigint LANGUAGE sql VOLATILE SECURITY INVOKER AS $$
    WITH stale AS (
        SELECT i.id FROM public.panda_delivery_intents i
        WHERE i.bot_id=p_bot AND i.status='handoff' AND i.lease_until<=clock_timestamp()
        ORDER BY i.lease_until,i.id FOR UPDATE SKIP LOCKED LIMIT 64
    ), uncertain AS (
        UPDATE public.panda_delivery_intents i
        SET status='unknown',lease_until=NULL,finished_at=clock_timestamp()
        FROM stale WHERE i.id=stale.id RETURNING i.id
    ), expired AS (
        SELECT i.id FROM public.panda_delivery_intents i
        WHERE i.bot_id=p_bot AND i.status IN ('pending','deferred','leased')
          AND i.expires_at<=clock_timestamp()
        ORDER BY i.expires_at,i.id FOR UPDATE SKIP LOCKED LIMIT 64
    ), cancelled AS (
        UPDATE public.panda_delivery_intents i
        SET status='cancelled',lease_until=NULL,finished_at=clock_timestamp()
        FROM expired WHERE i.id=expired.id RETURNING i.id
    )
    SELECT (SELECT count(*) FROM uncertain)+(SELECT count(*) FROM cancelled)
$$;

-- G-outbox SKIP LOCKED/epoch pattern. Scope is checked on every transition.
-- Earliest due first, priority breaks ties; fair chat pacing and critical
-- reserved capacity belong to the subsequent authorized scheduler.
CREATE FUNCTION public.panda_claim_delivery(p_bot bigint,p_profile text,p_stage text)
RETURNS TABLE(intent bigint,epoch bigint,binding_revision bigint)
LANGUAGE sql VOLATILE SECURITY INVOKER AS $$
    WITH candidate AS (
        SELECT i.id FROM public.panda_delivery_intents i
        JOIN public.panda_poll_streams s ON s.bot_id=i.bot_id
        WHERE i.bot_id=p_bot AND s.profile=p_profile AND s.stage=p_stage AND s.enabled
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

-- ONLY a trusted TOR transaction may call this primitive after locking and
-- validating live account/binding/consent/permissions/source and rate budget.
-- Returns a ledger ID, NOT a permit or a recipient. No caller/HTTP wiring
-- until the live eligibility authority is implemented. No network in the tx.
CREATE FUNCTION public.panda_mark_delivery_handoff(
    p_bot bigint,p_profile text,p_stage text,p_intent bigint,p_epoch bigint,p_revision bigint
) RETURNS bigint LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_attempt bigint;
BEGIN
    UPDATE public.panda_delivery_intents i
    SET status='handoff',attempts=i.attempts+1,lease_until=clock_timestamp()+interval '90 seconds'
    FROM public.panda_poll_streams s
    WHERE i.id=p_intent AND i.bot_id=p_bot AND s.bot_id=i.bot_id
      AND s.profile=p_profile AND s.stage=p_stage AND s.enabled
      AND i.epoch=p_epoch AND i.binding_revision=p_revision AND i.status='leased'
      AND i.lease_until>clock_timestamp() AND i.expires_at>clock_timestamp()
      AND i.attempts<12
      AND EXISTS (SELECT 1 FROM public.outbox_events e WHERE e.id=i.event_id);
    IF NOT FOUND THEN RETURN NULL; END IF;
    INSERT INTO public.panda_delivery_attempts(intent_id,epoch)
    VALUES(p_intent,p_epoch) RETURNING id INTO v_attempt;
    RETURN v_attempt;
END;
$$;

-- Exact attempt evidence, including late receipts after reaping. A duplicate
-- receipt returns true without touching a newer attempt. Conflicting evidence
-- is refused, not silently overwritten. No automatic resend from UNKNOWN.
CREATE FUNCTION public.panda_record_delivery(
    p_bot bigint,p_profile text,p_stage text,p_intent bigint,p_epoch bigint,p_attempt bigint,
    p_outcome text,p_message bigint,p_retry bigint
) RETURNS boolean LANGUAGE plpgsql VOLATILE SECURITY INVOKER AS $$
DECLARE
    v_intent public.panda_delivery_intents%ROWTYPE;
    v_attempt public.panda_delivery_attempts%ROWTYPE;
    v_status text;
    v_due timestamptz;
    v_now timestamptz := clock_timestamp();
BEGIN
    IF p_outcome IS NULL OR p_outcome NOT IN ('sent','rate_limited','blocked','moved','rejected','unknown')
       OR ((p_outcome='sent') <> (p_message IS NOT NULL))
       OR ((p_outcome='rate_limited') <> (p_retry IS NOT NULL))
       OR coalesce(p_message,1)<=0 OR coalesce(p_retry,1)<=0 THEN
        RAISE EXCEPTION 'invalid delivery receipt' USING ERRCODE='22023';
    END IF;
    SELECT i.* INTO v_intent FROM public.panda_delivery_intents i
    JOIN public.panda_poll_streams s ON s.bot_id=i.bot_id
    WHERE i.id=p_intent AND i.bot_id=p_bot AND s.profile=p_profile AND s.stage=p_stage
    FOR UPDATE OF i;
    IF NOT FOUND THEN RETURN false; END IF;
    SELECT a.* INTO v_attempt FROM public.panda_delivery_attempts a
    WHERE a.id=p_attempt AND a.intent_id=p_intent AND a.epoch=p_epoch FOR UPDATE;
    IF NOT FOUND THEN RETURN false; END IF;
    IF v_attempt.outcome IS NOT NULL THEN
        RETURN v_attempt.outcome=p_outcome AND v_attempt.message_id IS NOT DISTINCT FROM p_message
            AND v_attempt.retry_after_s IS NOT DISTINCT FROM p_retry;
    END IF;
    IF v_intent.epoch<>p_epoch OR v_intent.status NOT IN ('handoff','unknown') THEN
        RETURN false;
    END IF;

    v_status := p_outcome;
    v_due := v_intent.due_at;
    IF p_outcome='rate_limited' THEN
        -- Preserve the complete confirmed retry_after. If the delay exceeds
        -- relevance, cancel rather than shorten it or overflow an interval.
        IF p_retry::numeric >= extract(epoch FROM v_intent.expires_at-v_now) THEN
            v_status := 'cancelled';
        ELSIF v_intent.attempts>=12 THEN
            v_status := 'dead';
        ELSE
            v_status := 'deferred';
            v_due := v_now + make_interval(secs=>p_retry::double precision);
        END IF;
    END IF;
    UPDATE public.panda_delivery_attempts SET outcome=p_outcome,recorded_at=v_now,
        message_id=p_message,retry_after_s=p_retry WHERE id=p_attempt;
    UPDATE public.panda_delivery_intents SET status=v_status,due_at=v_due,lease_until=NULL,
        finished_at=CASE WHEN v_status='deferred' THEN NULL ELSE v_now END
    WHERE id=p_intent;
    RETURN true;
END;
$$;
