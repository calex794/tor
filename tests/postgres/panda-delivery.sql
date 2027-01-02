-- Disposable only; exercise the real transactions, with no external requests.
BEGIN;
DO $$
DECLARE
    v_bot constant bigint := 10202;
    v_event uuid;
    v_intent bigint;
    v_epoch bigint;
    v_rev bigint;
    v_attempt bigint;
    v_second bigint;
    v_late bigint;
    v_due timestamptz;
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade','tor_ci') THEN
        RAISE EXCEPTION 'disposable database required';
    END IF;
    INSERT INTO public.panda_poll_streams(bot_id,profile,stage)
    VALUES(v_bot,'admin','test');
    INSERT INTO public.outbox_events
        (event_type,schema_version,aggregate_kind,aggregate_id,dedupe_key,payload,required_consumers)
    VALUES('PandaDeliveryFixture',1,'book',0,'panda-delivery-fixture','{}',ARRAY['fixture'])
    RETURNING id INTO v_event;
    v_due := clock_timestamp()-interval '1 second';
    v_intent := public.panda_stage_delivery(v_bot,v_event,'fixture',1,1,3::smallint,
        v_due,v_due+interval '2 days');
    IF v_intent IS NULL OR public.panda_stage_delivery(v_bot,v_event,'fixture',1,2,0::smallint,
        v_due,v_due+interval '1 day') IS DISTINCT FROM v_intent THEN
        RAISE EXCEPTION 'business deduplication failed';
    END IF;
    IF EXISTS (SELECT FROM public.panda_claim_delivery(v_bot,'admin','test')) THEN
        RAISE EXCEPTION 'disabled stream claimed';
    END IF;
    UPDATE public.panda_poll_streams SET enabled=true WHERE bot_id=v_bot;
    IF EXISTS (SELECT FROM public.panda_claim_delivery(v_bot,'promo','test'))
       OR EXISTS (SELECT FROM public.panda_claim_delivery(v_bot,'admin','production')) THEN
        RAISE EXCEPTION 'foreign claim';
    END IF;
    SELECT epoch,binding_revision INTO STRICT v_epoch,v_rev
    FROM public.panda_claim_delivery(v_bot,'admin','test');
    IF v_rev<>1 OR EXISTS (SELECT FROM public.panda_claim_delivery(v_bot,'admin','test')) THEN
        RAISE EXCEPTION 'lease or immutable reference failed';
    END IF;
    UPDATE public.panda_delivery_intents SET lease_until=clock_timestamp()-interval '1 second'
    WHERE id=v_intent;
    SELECT epoch INTO STRICT v_epoch FROM public.panda_claim_delivery(v_bot,'admin','test');
    IF public.panda_mark_delivery_handoff(v_bot,'admin','test',v_intent,v_epoch-1,1) IS NOT NULL
       OR public.panda_mark_delivery_handoff(v_bot,'admin','test',v_intent,v_epoch,2) IS NOT NULL THEN
        RAISE EXCEPTION 'stale epoch/revision admitted';
    END IF;
    v_attempt := public.panda_mark_delivery_handoff(v_bot,'admin','test',v_intent,v_epoch,1);
    IF v_attempt IS NULL OR public.panda_mark_delivery_handoff(v_bot,'admin','test',v_intent,v_epoch,1)
        IS NOT NULL THEN RAISE EXCEPTION 'handoff issued twice'; END IF;
    IF public.panda_record_delivery(v_bot,'promo','test',v_intent,v_epoch,v_attempt,'sent',9,NULL) THEN
        RAISE EXCEPTION 'foreign receipt accepted';
    END IF;
    -- Mutations and their postconditions must be separate SQL statements.
    -- A subquery in the same expression can see the pre-mutation snapshot.
    IF public.panda_record_delivery(v_bot,'admin','test',v_intent,v_epoch,v_attempt,
        'rate_limited',NULL,3600) IS NOT TRUE THEN
        RAISE EXCEPTION 'rate limit receipt rejected';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM public.panda_delivery_intents i
        JOIN public.panda_delivery_attempts a ON a.intent_id=i.id AND a.epoch=i.epoch
        WHERE i.id=v_intent AND i.status='deferred' AND i.lease_until IS NULL
          AND a.id=v_attempt AND a.outcome='rate_limited' AND a.retry_after_s=3600
          AND i.due_at=a.recorded_at+interval '3600 seconds'
    ) THEN
        RAISE EXCEPTION 'retry_after not preserved from the receipt timestamp';
    END IF;
    IF EXISTS (SELECT FROM public.panda_claim_delivery(v_bot,'admin','test')) THEN
        RAISE EXCEPTION 'rate-limited delivery claimed early';
    END IF;
    UPDATE public.panda_delivery_intents SET due_at=clock_timestamp()-interval '1 second'
    WHERE id=v_intent;
    SELECT epoch INTO STRICT v_epoch FROM public.panda_claim_delivery(v_bot,'admin','test');
    v_second := public.panda_mark_delivery_handoff(v_bot,'admin','test',v_intent,v_epoch,1);
    IF v_second IS NULL THEN RAISE EXCEPTION 'second handoff missing'; END IF;
    IF public.panda_record_delivery(v_bot,'admin','test',v_intent,v_epoch-1,
        v_attempt,'rate_limited',NULL,3600) IS NOT TRUE THEN
        RAISE EXCEPTION 'duplicate rate limit receipt rejected';
    END IF;
    IF public.panda_record_delivery(v_bot,'admin','test',v_intent,v_epoch-1,v_attempt,
        'sent',9,NULL) IS NOT FALSE THEN
        RAISE EXCEPTION 'conflicting old receipt accepted';
    END IF;
    IF (SELECT status FROM public.panda_delivery_intents WHERE id=v_intent) IS DISTINCT FROM 'handoff' THEN
        RAISE EXCEPTION 'old receipt changed new attempt';
    END IF;
    UPDATE public.panda_delivery_intents SET lease_until=clock_timestamp()-interval '1 second'
    WHERE id=v_intent;
    IF public.panda_reap_delivery(v_bot) IS DISTINCT FROM 1 THEN
        RAISE EXCEPTION 'abandoned handoff was not reaped';
    END IF;
    IF (SELECT status FROM public.panda_delivery_intents WHERE id=v_intent) IS DISTINCT FROM 'unknown' THEN
        RAISE EXCEPTION 'abandoned handoff missing unknown state';
    END IF;
    IF EXISTS (SELECT FROM public.panda_claim_delivery(v_bot,'admin','test')) THEN
        RAISE EXCEPTION 'abandoned handoff was requeued';
    END IF;
    IF public.panda_record_delivery(v_bot,'admin','test',v_intent,v_epoch,v_second,
        'sent',12,NULL) IS NOT TRUE THEN
        RAISE EXCEPTION 'late confirmed receipt rejected';
    END IF;
    IF public.panda_record_delivery(v_bot,'admin','test',v_intent,v_epoch,v_second,
        'sent',12,NULL) IS NOT TRUE THEN
        RAISE EXCEPTION 'duplicate confirmed receipt rejected';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM public.panda_delivery_intents i
        JOIN public.panda_delivery_attempts a ON a.intent_id=i.id AND a.epoch=i.epoch
        WHERE i.id=v_intent AND i.status='sent' AND a.id=v_second
          AND a.outcome='sent' AND a.message_id=12
    ) THEN
        RAISE EXCEPTION 'late confirmed receipt not reconciled';
    END IF;
    IF EXISTS (SELECT FROM public.panda_claim_delivery(v_bot,'admin','test')) THEN
        RAISE EXCEPTION 'confirmed delivery requeued';
    END IF;
    IF (SELECT count(*) FROM public.panda_delivery_attempts WHERE intent_id=v_intent)<>2
       OR (SELECT delivered_at FROM public.outbox_events WHERE id=v_event) IS NOT NULL THEN
        RAISE EXCEPTION 'attempt history or local outbox isolation failed';
    END IF;

    v_late := public.panda_stage_delivery(v_bot,v_event,'expiry_fixture',1,1,0::smallint,
        v_due,v_due+interval '2 days');
    SELECT epoch INTO STRICT v_epoch FROM public.panda_claim_delivery(v_bot,'admin','test');
    v_attempt := public.panda_mark_delivery_handoff(v_bot,'admin','test',v_late,v_epoch,1);
    IF public.panda_record_delivery(v_bot,'admin','test',v_late,v_epoch,v_attempt,
        'rate_limited',NULL,9223372036854775807) IS NOT TRUE THEN
        RAISE EXCEPTION 'extreme retry_after receipt rejected';
    END IF;
    IF (SELECT status FROM public.panda_delivery_intents WHERE id=v_late) IS DISTINCT FROM 'cancelled'
       OR (SELECT retry_after_s FROM public.panda_delivery_attempts WHERE id=v_attempt)
           IS DISTINCT FROM 9223372036854775807 THEN
        RAISE EXCEPTION 'expiry or extreme retry_after mishandled';
    END IF;
END;
$$;
ROLLBACK;
