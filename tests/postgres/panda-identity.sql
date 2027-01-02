-- Disposable only: exercise both directions with exact browser/actor scope.
BEGIN;
DO $$
DECLARE
    v_user bigint;
    v_other bigint;
    v_admin bigint;
    v_id uuid;
    v_second uuid;
    v_binding bigint;
    v_event uuid;
    v_intent bigint;
    v_now timestamptz := clock_timestamp();
    a bytea := sha256('panda-fixture-session-a'::bytea);
    b bytea := sha256('panda-fixture-session-b'::bytea);
    c bytea := sha256('panda-fixture-session-c'::bytea);
    d bytea := sha256('panda-fixture-session-admin'::bytea);
    link1 bytea := sha256('panda-fixture-link-one'::bytea);
    link2 bytea := sha256('panda-fixture-link-two'::bytea);
    link3 bytea := sha256('panda-fixture-link-three'::bytea);
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade','tor_ci') THEN
        RAISE EXCEPTION 'disposable database required';
    END IF;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-link-a@example.invalid','Panda A','$argon2id$fixture') RETURNING id INTO v_user;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-link-b@example.invalid','Panda B','$argon2id$fixture') RETURNING id INTO v_other;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-link-admin@example.invalid','Panda Admin','$argon2id$fixture') RETURNING id INTO v_admin;
    INSERT INTO public.account_roles(user_id,role,is_active) VALUES(v_admin,'administrator',true);
    INSERT INTO public.sessions(token_hash,user_id,expires_at)
    VALUES(a,v_user,v_now+interval '1 hour'),(b,v_user,v_now+interval '1 hour'),
        (c,v_other,v_now+interval '1 hour'),(d,v_admin,v_now+interval '1 hour');
    INSERT INTO public.panda_poll_streams(bot_id,profile,stage,enabled)
    VALUES(10301,'tor','test',true),(10302,'promo','test',true),(10303,'tor','production',true),
        (10304,'admin','test',true);

    IF public.panda_issue_link(10304,'test',link1,a,NULL,NULL) IS NOT NULL
       OR public.panda_issue_link(10301,'test',link1,d,NULL,NULL) IS NOT NULL THEN
        RAISE EXCEPTION 'privileged link without step-up';
    END IF;
    v_id := public.panda_issue_link(10301,'test',link1,a,NULL,NULL);
    IF v_id IS NULL OR public.panda_issue_link(10301,'test',link2,a,NULL,NULL) IS NOT NULL
       OR public.panda_attach_link(10302,'test',link1,NULL,2001,2001) IS NOT NULL
       OR public.panda_attach_link(10303,'production',link1,NULL,2001,2001) IS NOT NULL
       OR public.panda_attach_link(10301,'test',link1,NULL,2001,-42) IS NOT NULL THEN
        RAISE EXCEPTION 'issuance throttle, stage, bot or private actor fence failed';
    END IF;
    IF public.panda_attach_link(10301,'test',link1,NULL,2001,2001) IS DISTINCT FROM v_id
       OR public.panda_attach_link(10301,'test',link1,NULL,2002,2002) IS NOT NULL
       OR public.panda_confirm_link(v_id,10301,'test',a,NULL,NULL) IS NOT NULL THEN
        RAISE EXCEPTION 'candidate replaced or web finished before bot';
    END IF;
    IF public.panda_confirm_link(v_id,10301,'test',NULL,2002,2002) IS NOT NULL
       OR public.panda_confirm_link(v_id,10301,'test',NULL,2001,2001) IS DISTINCT FROM 0 THEN
        RAISE EXCEPTION 'bot confirmation fence failed';
    END IF;
    IF public.panda_confirm_link(v_id,10301,'test',b,NULL,NULL) IS NOT NULL
       OR public.panda_confirm_link(v_id,10301,'test',c,NULL,NULL) IS NOT NULL THEN
        RAISE EXCEPTION 'foreign web session admitted';
    END IF;
    v_binding := public.panda_confirm_link(v_id,10301,'test',a,NULL,NULL);
    IF v_binding IS NULL OR v_binding<=0
       OR public.panda_confirm_link(v_id,10301,'test',a,NULL,NULL) IS NOT NULL THEN
        RAISE EXCEPTION 'finalization or replay fence failed';
    END IF;
    IF (SELECT count(*) FROM public.panda_bot_contacts WHERE binding_id=v_binding)<>1 THEN
        RAISE EXCEPTION 'link granted another bot contact';
    END IF;

    -- The reverse direction can explicitly enroll the second bot without
    -- replacing the shared binding. Opening the link is not confirmation.
    v_second := public.panda_issue_link(10302,'test',link2,NULL,2001,2001);
    IF v_second IS NULL OR public.panda_attach_link(10302,'test',link2,a,NULL,NULL) IS DISTINCT FROM v_second
       OR public.panda_attach_link(10302,'test',link2,c,NULL,NULL) IS NOT NULL
       OR public.panda_confirm_link(v_second,10302,'test',NULL,2001,2001) IS NOT NULL THEN
        RAISE EXCEPTION 'reverse candidate or order failed';
    END IF;
    IF public.panda_confirm_link(v_second,10302,'test',a,NULL,NULL) IS DISTINCT FROM 0 THEN
        RAISE EXCEPTION 'reverse web confirmation failed';
    END IF;
    IF public.panda_confirm_link(v_second,10302,'test',NULL,2001,2001) IS DISTINCT FROM v_binding THEN
        RAISE EXCEPTION 'reverse finalization did not reuse binding';
    END IF;
    IF (SELECT count(*) FROM public.panda_bot_contacts WHERE binding_id=v_binding)<>2 THEN
        RAISE EXCEPTION 'second confirmed bot contact missing';
    END IF;

    -- Occupied Telegram identity must not be reassigned to another TOR user.
    v_second := public.panda_issue_link(10301,'test',link3,c,NULL,NULL);
    IF v_second IS NULL OR public.panda_attach_link(10301,'test',link3,NULL,2001,2001) IS DISTINCT FROM v_second
       OR public.panda_confirm_link(v_second,10301,'test',NULL,2001,2001) IS DISTINCT FROM 0
       OR public.panda_confirm_link(v_second,10301,'test',c,NULL,NULL) IS NOT NULL THEN
        RAISE EXCEPTION 'occupied binding overwritten';
    END IF;

    INSERT INTO public.outbox_events(event_type,schema_version,aggregate_kind,aggregate_id,
        dedupe_key,payload,required_consumers)
    VALUES('PandaIdentityFixture',1,'user',v_user,'panda-identity-fixture','{}',ARRAY['fixture'])
    RETURNING id INTO v_event;
    v_intent := public.panda_stage_delivery(10301,v_event,'fixture',v_user,v_binding,
        0::smallint,v_now,v_now+interval '1 hour');
    IF v_intent IS NULL OR public.panda_revoke_link('test',NULL,10303,2001,2001)
       OR public.panda_revoke_link('test',NULL,10301,2002,2002) THEN
        RAISE EXCEPTION 'foreign revoke admitted';
    END IF;
    IF NOT public.panda_revoke_link('test',NULL,10302,2001,2001) THEN
        RAISE EXCEPTION 'confirmed bot revoke failed';
    END IF;
    IF (SELECT revoked_at IS NULL FROM public.panda_identity_bindings WHERE id=v_binding)
       OR EXISTS (SELECT 1 FROM public.panda_bot_contacts WHERE binding_id=v_binding AND status<>'revoked')
       OR (SELECT status FROM public.panda_delivery_intents WHERE id=v_intent)<>'cancelled'
       OR public.panda_revoke_link('test',a,NULL,NULL,NULL) THEN
        RAISE EXCEPTION 'revoke failed to fence contacts and queued work';
    END IF;

    -- Simulate elapsed cooldown using disposable fixture timestamps.
    UPDATE public.panda_link_challenges SET issued_at=v_now-interval '1 minute',expires_at=v_now+interval '1 minute';
    v_second := public.panda_issue_link(10301,'test',sha256('expired'::bytea),a,NULL,NULL);
    UPDATE public.panda_link_challenges SET issued_at=v_now-interval '2 minutes',
        expires_at=v_now-interval '1 minute' WHERE id=v_second;
    IF public.panda_attach_link(10301,'test',sha256('expired'::bytea),NULL,2001,2001) IS NOT NULL THEN
        RAISE EXCEPTION 'expired proof accepted';
    END IF;
    v_second := public.panda_issue_link(10301,'test',sha256('new-binding'::bytea),a,NULL,NULL);
    IF v_second IS NULL OR public.panda_attach_link(10301,'test',sha256('new-binding'::bytea),NULL,2001,2001)
        IS DISTINCT FROM v_second
       OR public.panda_confirm_link(v_second,10301,'test',NULL,2001,2001) IS DISTINCT FROM 0 THEN
        RAISE EXCEPTION 'new proof fixture failed';
    END IF;
    UPDATE public.sessions SET revoked_at=clock_timestamp() WHERE token_hash=a;
    IF public.panda_confirm_link(v_second,10301,'test',a,NULL,NULL) IS NOT NULL THEN
        RAISE EXCEPTION 'revoked original browser session accepted';
    END IF;
    IF EXISTS (SELECT 1 FROM public.panda_identity_bindings WHERE user_id=v_user AND revoked_at IS NULL) THEN
        RAISE EXCEPTION 'old challenge revived revoked identity';
    END IF;

    -- The original Telegram cannot be changed through a bot-origin request.
    -- The same new pair may explicitly complete a site-origin request instead.
    v_second := public.panda_issue_link(10302,'test',sha256('change-from-bot'::bytea),NULL,2003,2003);
    IF v_second IS NULL OR public.panda_attach_link(10302,'test',sha256('change-from-bot'::bytea),b,NULL,NULL)
        IS DISTINCT FROM v_second THEN RAISE EXCEPTION 'change fixture attach failed'; END IF;
    IF public.panda_confirm_link(v_second,10302,'test',b,NULL,NULL) IS DISTINCT FROM 0 THEN
        RAISE EXCEPTION 'change fixture web confirmation failed';
    END IF;
    IF public.panda_confirm_link(v_second,10302,'test',NULL,2003,2003) IS NOT NULL THEN
        RAISE EXCEPTION 'bot initiated identity change admitted';
    END IF;
    UPDATE public.panda_link_challenges SET issued_at=v_now-interval '1 minute',expires_at=v_now+interval '1 minute';
    v_second := public.panda_issue_link(10301,'test',sha256('change-from-web'::bytea),b,NULL,NULL);
    IF v_second IS NULL OR public.panda_attach_link(10301,'test',sha256('change-from-web'::bytea),NULL,2003,2003)
        IS DISTINCT FROM v_second THEN RAISE EXCEPTION 'web change attach failed'; END IF;
    IF public.panda_confirm_link(v_second,10301,'test',NULL,2003,2003) IS DISTINCT FROM 0 THEN
        RAISE EXCEPTION 'web change bot confirmation failed';
    END IF;
    IF coalesce(public.panda_confirm_link(v_second,10301,'test',b,NULL,NULL),0)<=v_binding THEN
        RAISE EXCEPTION 'binding revision reused or web change denied';
    END IF;
    IF NOT public.panda_revoke_link('test',b,NULL,NULL,NULL) THEN
        RAISE EXCEPTION 'web revoke failed';
    END IF;
END;
$$;
ROLLBACK;
