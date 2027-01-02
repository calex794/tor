-- Disposable fixture: CAS, consent cancellation, durable test request identity.
BEGIN;
DO $$
DECLARE
    v_user bigint;
    v_other bigint;
    v_binding bigint;
    v_other_binding bigint;
    v_intent bigint;
    v_next bigint;
    v_epoch bigint;
    v_attempt bigint;
    v_destination bigint;
    v_event uuid;
    state record;
    bot constant bigint := 10521;
    a bytea := sha256('panda-test-consent-a'::bytea);
    b bytea := sha256('panda-test-consent-b'::bytea);
    request_one uuid := gen_random_uuid();
    request_two uuid := gen_random_uuid();
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade','tor_ci') THEN
        RAISE EXCEPTION 'disposable database required';
    END IF;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-consent-test@example.invalid','Consent fixture','$argon2id$fixture')
    RETURNING id INTO v_user;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-consent-other@example.invalid','Other fixture','$argon2id$fixture')
    RETURNING id INTO v_other;
    INSERT INTO public.account_roles(user_id,role,is_active)
    VALUES(v_user,'administrator',true),(v_other,'administrator',true);
    INSERT INTO public.sessions(token_hash,user_id,expires_at)
    VALUES(a,v_user,clock_timestamp()+interval '1 hour'),
          (b,v_other,clock_timestamp()+interval '1 hour');
    INSERT INTO public.panda_poll_streams(bot_id,profile,stage,enabled)
    VALUES(bot,'admin','test',true),(bot+1,'admin','production',true),(bot+2,'tor','test',true);
    INSERT INTO public.panda_identity_bindings(stage,user_id,telegram_user_id)
    VALUES('test',v_user,5201) RETURNING id INTO v_binding;
    INSERT INTO public.panda_identity_bindings(stage,user_id,telegram_user_id)
    VALUES('test',v_other,5202) RETURNING id INTO v_other_binding;
    INSERT INTO public.panda_bot_contacts(binding_id,bot_id,stage,telegram_user_id,chat_id,status)
    VALUES(v_binding,bot,'test',5201,5201,'available'),
          (v_other_binding,bot,'test',5202,5202,'available'),
          (v_binding,bot+2,'test',5201,5201,'available');

    SELECT * INTO STRICT state FROM public.panda_admin_test_notification_context(a,bot,v_binding);
    IF NOT state.paused OR state.mode<>'off' OR state.channel_revision<>0
       OR state.category_revision<>0 OR NOT state.contact_ready THEN
        RAISE EXCEPTION 'missing settings did not default off';
    END IF;
    IF public.panda_admin_test_enqueue(a,bot,v_binding,0,0,request_one) IS NOT NULL
       OR public.panda_admin_test_set_consent(b,bot,v_binding,0,0,false,'immediate')
       OR public.panda_admin_test_set_consent(a,bot,v_other_binding,0,0,false,'immediate')
       OR public.panda_admin_test_set_consent(a,bot+1,v_binding,0,0,false,'immediate')
       OR public.panda_admin_test_set_consent(a,bot+2,v_binding,0,0,false,'immediate')
       OR public.panda_admin_test_set_consent(a,bot,v_binding,0,0,false,'digest') THEN
        RAISE EXCEPTION 'foreign scope, default-off, or digest accepted';
    END IF;
    IF NOT public.panda_admin_test_set_consent(a,bot,v_binding,0,0,false,'immediate') THEN
        RAISE EXCEPTION 'explicit consent rejected';
    END IF;
    SELECT * INTO STRICT state FROM public.panda_admin_test_notification_context(a,bot,v_binding);
    IF state.paused OR state.mode<>'immediate' OR state.channel_revision<>1
       OR state.category_revision<>1 THEN RAISE EXCEPTION 'consent revisions missing'; END IF;
    IF public.panda_admin_test_enqueue(a,bot,v_binding,0,0,request_one) IS NOT NULL
       OR public.panda_admin_test_enqueue(b,bot,v_binding,1,1,request_one) IS NOT NULL THEN
        RAISE EXCEPTION 'stale or foreign request admitted';
    END IF;

    v_intent := public.panda_admin_test_enqueue(a,bot,v_binding,1,1,request_one);
    IF v_intent IS NULL THEN RAISE EXCEPTION 'test intent missing'; END IF;
    IF public.panda_admin_test_enqueue(a,bot,v_binding,1,1,request_one) IS DISTINCT FROM v_intent
       OR public.panda_admin_test_enqueue(a,bot,v_binding,1,1,request_two) IS NOT NULL THEN
        RAISE EXCEPTION 'idempotency or test pacing failed';
    END IF;
    SELECT event_id INTO v_event FROM public.panda_delivery_intents WHERE id=v_intent;
    IF NOT EXISTS (
        SELECT 1 FROM public.outbox_events e JOIN public.event_deliveries d ON d.event_id=e.id
        WHERE e.id=v_event AND e.delivered_at IS NOT NULL AND e.payload='{}'
          AND e.required_consumers=ARRAY['panda-admin-test-stage-v1']
          AND d.consumer='panda-admin-test-stage-v1'
    ) THEN RAISE EXCEPTION 'atomic local staging evidence missing'; END IF;

    SELECT epoch INTO STRICT v_epoch FROM public.panda_claim_admin_test_delivery(bot,'admin','test');
    IF NOT public.panda_admin_test_set_consent(a,bot,v_binding,1,1,true,'off') THEN
        RAISE EXCEPTION 'opt-out failed';
    END IF;
    IF public.panda_admin_test_set_consent(a,bot,v_binding,1,1,false,'immediate')
       OR public.panda_admin_test_enqueue(a,bot,v_binding,2,2,request_one) IS NOT NULL
       OR EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
          bot,'admin','test',v_intent,v_epoch,v_binding))
       OR (SELECT status FROM public.panda_delivery_intents WHERE id=v_intent)<>'cancelled' THEN
        RAISE EXCEPTION 'stale consent or leased intent revived';
    END IF;
    IF NOT public.panda_admin_test_set_consent(a,bot,v_binding,2,2,false,'immediate') THEN
        RAISE EXCEPTION 'fresh explicit consent rejected';
    END IF;
    -- The request key survives removal of the local source/consumer record.
    DELETE FROM public.event_deliveries WHERE event_id=v_event;
    DELETE FROM public.outbox_events WHERE id=v_event;
    IF public.panda_admin_test_enqueue(a,bot,v_binding,3,3,request_one) IS DISTINCT FROM v_intent
       OR EXISTS (SELECT FROM public.panda_claim_admin_test_delivery(bot,'admin','test')) THEN
        RAISE EXCEPTION 'old request recreated after source removal or opt-in';
    END IF;
    -- Simulate elapsed admission cooldown, not a production clock mutation.
    UPDATE public.panda_delivery_intents SET created_at=clock_timestamp()-interval '61 seconds'
    WHERE id=v_intent;
    v_next := public.panda_admin_test_enqueue(a,bot,v_binding,3,3,request_two);
    SELECT epoch INTO STRICT v_epoch FROM public.panda_claim_admin_test_delivery(bot,'admin','test');
    SELECT attempt,destination INTO STRICT v_attempt,v_destination
    FROM public.panda_begin_admin_test_delivery(bot,'admin','test',v_next,v_epoch,v_binding);
    IF v_attempt IS NULL OR v_destination<>5201 THEN RAISE EXCEPTION 'test grant missing'; END IF;

    -- Opt-out remains possible when contact is blocked and stream is stopped.
    UPDATE public.panda_bot_contacts SET status='blocked' WHERE binding_id=v_binding AND bot_id=bot;
    UPDATE public.panda_poll_streams SET enabled=false WHERE bot_id=bot;
    IF NOT public.panda_admin_test_set_consent(a,bot,v_binding,3,3,true,'off')
       OR public.panda_admin_test_set_consent(a,bot,v_binding,4,4,false,'immediate')
       OR (SELECT status FROM public.panda_delivery_intents WHERE id=v_next)<>'handoff' THEN
        RAISE EXCEPTION 'offline opt-out or preservation of handed-off work failed';
    END IF;
    IF NOT public.panda_record_admin_test_delivery(bot,'admin','test',v_next,v_epoch,v_binding,
        v_attempt,'unknown',NULL,NULL,NULL) THEN RAISE EXCEPTION 'past receipt lost'; END IF;
    UPDATE public.panda_poll_streams SET enabled=true WHERE bot_id=bot;
    UPDATE public.panda_bot_contacts SET status='available' WHERE binding_id=v_binding AND bot_id=bot;
    IF public.panda_admin_test_enqueue(a,bot,v_binding,4,4,gen_random_uuid()) IS NOT NULL
       OR EXISTS (SELECT FROM public.panda_claim_admin_test_delivery(bot,'admin','test')) THEN
        RAISE EXCEPTION 'contact recovery restored consent or unknown work';
    END IF;
    -- Re-enable after a handed-off request was paused, before its late 429.
    IF NOT public.panda_admin_test_set_consent(a,bot,v_binding,4,4,false,'immediate') THEN
        RAISE EXCEPTION 'fresh consent rejected';
    END IF;
    UPDATE public.panda_delivery_intents SET created_at=clock_timestamp()-interval '61 seconds'
    WHERE id=v_next;
    UPDATE public.panda_delivery_attempts SET handed_at=clock_timestamp()-interval '61 seconds'
    WHERE id=v_attempt;
    v_next := public.panda_admin_test_enqueue(a,bot,v_binding,5,5,gen_random_uuid());
    SELECT epoch INTO STRICT v_epoch FROM public.panda_claim_admin_test_delivery(bot,'admin','test');
    SELECT attempt,destination INTO STRICT v_attempt,v_destination
    FROM public.panda_begin_admin_test_delivery(bot,'admin','test',v_next,v_epoch,v_binding);
    -- Separate statements: subqueries must see the preceding mutations.
    IF public.panda_admin_test_set_consent(a,bot,v_binding,5,5,true,'immediate') IS NOT TRUE THEN
        RAISE EXCEPTION 'pause after handoff rejected';
    END IF;
    IF NOT EXISTS (SELECT 1 FROM public.panda_delivery_intents
                   WHERE id=v_next AND status='handoff' AND retry_cancelled_at IS NOT NULL) THEN
        RAISE EXCEPTION 'pause did not fence the in-flight attempt';
    END IF;
    IF public.panda_admin_test_set_consent(a,bot,v_binding,6,6,false,'immediate') IS NOT TRUE THEN
        RAISE EXCEPTION 'resume after handoff rejected';
    END IF;
    IF public.panda_record_admin_test_delivery(bot,'admin','test',v_next,v_epoch,v_binding,
           v_attempt,'rate_limited',NULL,30,NULL) IS NOT TRUE THEN
        RAISE EXCEPTION 'late 429 receipt rejected';
    END IF;
    IF (SELECT status FROM public.panda_delivery_intents WHERE id=v_next) IS DISTINCT FROM 'cancelled'
       OR (SELECT retry_after_s FROM public.panda_delivery_attempts WHERE id=v_attempt) IS DISTINCT FROM 30
       OR EXISTS (SELECT FROM public.panda_claim_admin_test_delivery(bot,'admin','test')) THEN
        RAISE EXCEPTION 'late 429 resurrected work or lost its receipt';
    END IF;
    UPDATE public.account_roles SET is_active=false WHERE user_id=v_user AND role='administrator';
    IF EXISTS (SELECT FROM public.panda_admin_test_notification_context(a,bot,v_binding))
       OR public.panda_admin_test_set_consent(a,bot,v_binding,7,7,false,'immediate') THEN
        RAISE EXCEPTION 'revoked administrator retained access';
    END IF;
END;
$$;
ROLLBACK;
