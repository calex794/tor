-- Disposable only: exercise the exact test grant without provisioning real identities.
BEGIN;
DO $$
DECLARE
    v_bot constant bigint := 10411;
    v_user bigint;
    v_other bigint;
    v_binding bigint;
    v_event uuid;
    v_second_event uuid;
    v_intent bigint;
    v_second bigint;
    v_epoch bigint;
    v_second_epoch bigint;
    v_attempt bigint;
    v_destination bigint;
    v_now timestamptz := clock_timestamp();
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade','tor_ci') THEN
        RAISE EXCEPTION 'disposable database required';
    END IF;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-admin-grant@example.invalid','Grant fixture','$argon2id$fixture')
    RETURNING id INTO v_user;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-admin-grant-other@example.invalid','Other fixture','$argon2id$fixture')
    RETURNING id INTO v_other;
    INSERT INTO public.account_roles(user_id,role,is_active) VALUES(v_user,'administrator',true);
    INSERT INTO public.panda_poll_streams(bot_id,profile,stage,enabled)
    VALUES(v_bot,'admin','test',true);
    -- Test fixtures only. Do not create a production enrollment bypass.
    INSERT INTO public.panda_identity_bindings(stage,user_id,telegram_user_id)
    VALUES('test',v_user,4001) RETURNING id INTO v_binding;
    INSERT INTO public.panda_bot_contacts(binding_id,bot_id,stage,telegram_user_id,chat_id,status)
    VALUES(v_binding,v_bot,'test',4001,4001,'available');
    INSERT INTO public.outbox_events(event_type,schema_version,aggregate_kind,aggregate_id,
        dedupe_key,payload,required_consumers)
    VALUES('PandaAdminTestNotification',1,'user',v_user,'panda-admin-grant-one','{}',ARRAY['fixture'])
    RETURNING id INTO v_event;
    v_intent := public.panda_stage_delivery(v_bot,v_event,'admin_test',v_user,v_binding,
        0::smallint,v_now,v_now+interval '10 minutes');
    SELECT epoch INTO STRICT v_epoch FROM public.panda_claim_delivery(v_bot,'admin','test');

    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'contact without consent granted';
    END IF;
    INSERT INTO public.panda_notification_channels(binding_id,bot_id)
    VALUES(v_binding,v_bot);
    INSERT INTO public.panda_notification_preferences(binding_id,bot_id,category)
    VALUES(v_binding,v_bot,'admin_test');
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'default preference granted';
    END IF;
    UPDATE public.panda_notification_channels SET paused=false WHERE binding_id=v_binding;
    UPDATE public.panda_notification_preferences SET mode='digest' WHERE binding_id=v_binding;
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'digest preference granted as immediate';
    END IF;
    UPDATE public.panda_notification_preferences SET mode='immediate' WHERE binding_id=v_binding;
    UPDATE public.panda_notification_channels SET paused=true WHERE binding_id=v_binding;
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'paused channel granted';
    END IF;
    UPDATE public.panda_notification_channels SET paused=false WHERE binding_id=v_binding;

    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','production',v_intent,v_epoch,v_binding))
       OR EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'tor','test',v_intent,v_epoch,v_binding))
       OR EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch+1,v_binding))
       OR EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding+1)) THEN
        RAISE EXCEPTION 'foreign scope or stale lease granted';
    END IF;
    UPDATE public.account_roles SET is_active=false WHERE user_id=v_user AND role='administrator';
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'revoked administrator granted';
    END IF;
    UPDATE public.account_roles SET is_active=true WHERE user_id=v_user AND role='administrator';
    UPDATE public.panda_identity_bindings SET revoked_at=clock_timestamp() WHERE id=v_binding;
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'revoked binding granted';
    END IF;
    UPDATE public.panda_identity_bindings SET revoked_at=NULL WHERE id=v_binding;
    UPDATE public.panda_bot_contacts SET status='blocked' WHERE binding_id=v_binding;
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'blocked contact granted';
    END IF;
    UPDATE public.panda_bot_contacts SET status='available' WHERE binding_id=v_binding;
    UPDATE public.outbox_events SET aggregate_id=v_other WHERE id=v_event;
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'foreign source recipient granted';
    END IF;
    UPDATE public.outbox_events SET aggregate_id=v_user,payload='{"text":"untrusted"}' WHERE id=v_event;
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'arbitrary source payload granted';
    END IF;
    UPDATE public.outbox_events SET payload='{}' WHERE id=v_event;
    IF EXISTS (SELECT FROM public.panda_delivery_attempts WHERE intent_id=v_intent) THEN
        RAISE EXCEPTION 'denied grant created attempt';
    END IF;

    SELECT attempt,destination INTO STRICT v_attempt,v_destination
    FROM public.panda_begin_admin_test_delivery(v_bot,'admin','test',v_intent,v_epoch,v_binding);
    IF v_attempt IS NULL OR v_destination IS DISTINCT FROM 4001 THEN
        RAISE EXCEPTION 'valid test grant missing';
    END IF;
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_intent,v_epoch,v_binding)) THEN
        RAISE EXCEPTION 'duplicate grant';
    END IF;
    IF public.panda_record_delivery(v_bot,'admin','test',v_intent,v_epoch,v_attempt,
        'sent',123,NULL) IS NOT TRUE THEN RAISE EXCEPTION 'receipt rejected'; END IF;

    INSERT INTO public.outbox_events(event_type,schema_version,aggregate_kind,aggregate_id,
        dedupe_key,payload,required_consumers)
    VALUES('PandaAdminTestNotification',1,'user',v_user,'panda-admin-grant-two','{}',ARRAY['fixture'])
    RETURNING id INTO v_second_event;
    v_second := public.panda_stage_delivery(v_bot,v_second_event,'admin_test',v_user,v_binding,
        0::smallint,v_now,v_now+interval '10 minutes');
    SELECT epoch INTO STRICT v_second_epoch FROM public.panda_claim_delivery(v_bot,'admin','test');
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_second,v_second_epoch,v_binding)) THEN
        RAISE EXCEPTION 'test rate budget exceeded';
    END IF;
    UPDATE public.panda_delivery_attempts SET handed_at=clock_timestamp()-interval '61 seconds'
    WHERE id=v_attempt;
    UPDATE public.panda_notification_preferences SET mode='off',revision=revision+1
    WHERE binding_id=v_binding AND category='admin_test';
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_second,v_second_epoch,v_binding)) THEN
        RAISE EXCEPTION 'revoked consent granted';
    END IF;
    UPDATE public.panda_notification_preferences SET mode='immediate',revision=revision+1
    WHERE binding_id=v_binding AND category='admin_test';
    DELETE FROM public.outbox_events WHERE id=v_second_event;
    IF EXISTS (SELECT FROM public.panda_begin_admin_test_delivery(
        v_bot,'admin','test',v_second,v_second_epoch,v_binding)) THEN
        RAISE EXCEPTION 'missing source granted';
    END IF;
    IF EXISTS (SELECT FROM public.panda_delivery_attempts WHERE intent_id=v_second) THEN
        RAISE EXCEPTION 'denied second grant created attempt';
    END IF;
END;
$$;
ROLLBACK;
