-- Disposable only: exact password proof and two-sided Admin test enrollment.
BEGIN;
DO $$
DECLARE
    v_user bigint;
    v_other bigint;
    v_id uuid;
    v_session uuid;
    v_binding bigint;
    v_intent bytea;
    v_now timestamptz;
    a bytea := sha256('panda-admin-link-session-a'::bytea);
    b bytea := sha256('panda-admin-link-session-b'::bytea);
    c bytea := sha256('panda-admin-link-session-c'::bytea);
    secret bytea := sha256('panda-admin-link-fixture'::bytea);
    proof bytea := sha256('panda-admin-step-up-fixture'::bytea);
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade','tor_ci') THEN
        RAISE EXCEPTION 'disposable database required';
    END IF;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-admin-link@example.invalid','Link fixture','$argon2id$fixture')
    RETURNING id INTO v_user;
    INSERT INTO public.users(email_normalized,display_name,password_hash)
    VALUES('panda-admin-link-other@example.invalid','Other fixture','$argon2id$fixture')
    RETURNING id INTO v_other;
    INSERT INTO public.account_roles(user_id,role,is_active)
    VALUES(v_user,'administrator',true);
    INSERT INTO public.sessions(token_hash,user_id,expires_at)
    VALUES(a,v_user,clock_timestamp()+interval '1 hour') RETURNING session_id INTO v_session;
    INSERT INTO public.sessions(token_hash,user_id,expires_at)
    VALUES(b,v_user,clock_timestamp()+interval '1 hour'),(c,v_other,clock_timestamp()+interval '1 hour');
    INSERT INTO public.panda_poll_streams(bot_id,profile,stage,enabled)
    VALUES(10501,'admin','test',true),(10502,'admin','production',true),(10503,'tor','test',true);

    IF public.panda_admin_test_issue_link(10501,secret,c) IS NOT NULL
       OR public.panda_admin_test_issue_link(10502,secret,a) IS NOT NULL
       OR public.panda_admin_test_issue_link(10503,secret,a) IS NOT NULL
       OR public.panda_issue_link(10501,'test',secret,a,NULL,NULL) IS NOT NULL THEN
        RAISE EXCEPTION 'wrong profile/stage/role or ordinary privileged path admitted';
    END IF;
    v_id := public.panda_admin_test_issue_link(10501,secret,a);
    IF v_id IS NULL THEN RAISE EXCEPTION 'challenge not issued'; END IF;
    IF public.panda_admin_test_issue_link(10501,sha256('another'::bytea),a) IS NOT NULL THEN
        RAISE EXCEPTION 'issuance throttle missing';
    END IF;
    IF public.panda_admin_test_attach_link(10501,secret,5001,-5001) IS NOT NULL
       OR public.panda_admin_test_attach_link(10502,secret,5001,5001) IS NOT NULL THEN
        RAISE EXCEPTION 'foreign or group actor admitted';
    END IF;
    IF public.panda_admin_test_attach_link(10501,secret,5001,5001) IS DISTINCT FROM v_id THEN
        RAISE EXCEPTION 'attach failed';
    END IF;
    IF public.panda_admin_test_attach_link(10501,secret,5002,5002) IS NOT NULL
       OR public.panda_admin_test_confirm_bot(v_id,10501,5002,5002)
       OR EXISTS (SELECT FROM public.panda_admin_test_link_review(v_id,10501,a)) THEN
        RAISE EXCEPTION 'candidate replaced or review before bot confirmation';
    END IF;
    IF NOT public.panda_admin_test_confirm_bot(v_id,10501,5001,5001) THEN
        RAISE EXCEPTION 'bot confirmation missing';
    END IF;
    IF EXISTS (SELECT FROM public.panda_admin_test_link_review(v_id,10501,b))
       OR EXISTS (SELECT FROM public.panda_admin_test_link_review(v_id,10501,c))
       OR public.panda_admin_test_confirm_web(v_id,10501,a,proof,5001) IS NOT NULL THEN
        RAISE EXCEPTION 'wrong session or missing password proof admitted';
    END IF;

    SELECT intent_digest INTO STRICT v_intent
    FROM public.panda_admin_test_link_review(v_id,10501,a);
    v_now := clock_timestamp();
    -- Synthetic proof row only in the disposable DB. The Rust test exercises
    -- the real password verifier and A-owned proof issuer separately.
    UPDATE public.sessions SET step_up_proof_hash=proof,
        step_up_scope='panda.admin.link.test.v1',step_up_resource_id=10501,
        step_up_revision=5001,step_up_payload_digest=v_intent,
        step_up_issued_at=v_now-interval '6 minutes',step_up_expires_at=v_now-interval '1 minute'
    WHERE session_id=v_session;
    IF public.panda_admin_test_confirm_web(v_id,10501,a,proof,5001) IS NOT NULL THEN
        RAISE EXCEPTION 'expired proof admitted';
    END IF;
    UPDATE public.sessions SET step_up_issued_at=v_now,step_up_expires_at=v_now+interval '5 minutes',
        step_up_scope='finance.refund.approve.v1' WHERE session_id=v_session;
    IF public.panda_admin_test_confirm_web(v_id,10501,a,proof,5001) IS NOT NULL THEN
        RAISE EXCEPTION 'foreign proof scope admitted';
    END IF;
    UPDATE public.sessions SET step_up_scope='panda.admin.link.test.v1',
        step_up_payload_digest=sha256('wrong-intent'::bytea) WHERE session_id=v_session;
    IF public.panda_admin_test_confirm_web(v_id,10501,a,proof,5001) IS NOT NULL THEN
        RAISE EXCEPTION 'wrong payload admitted';
    END IF;
    UPDATE public.sessions SET step_up_payload_digest=v_intent WHERE session_id=v_session;
    IF public.panda_admin_test_confirm_web(v_id,10501,a,proof,5002) IS NOT NULL
       OR public.panda_admin_test_confirm_web(v_id,10501,b,proof,5001) IS NOT NULL
       OR public.panda_admin_test_confirm_web(v_id,10501,a,secret,5001) IS NOT NULL THEN
        RAISE EXCEPTION 'wrong pair/session/proof admitted';
    END IF;
    UPDATE public.account_roles SET is_active=false WHERE user_id=v_user AND role='administrator';
    IF public.panda_admin_test_confirm_web(v_id,10501,a,proof,5001) IS NOT NULL THEN
        RAISE EXCEPTION 'revoked administrator admitted';
    END IF;
    UPDATE public.account_roles SET is_active=true WHERE user_id=v_user AND role='administrator';
    IF (SELECT step_up_used_at FROM public.sessions WHERE session_id=v_session) IS NOT NULL THEN
        RAISE EXCEPTION 'denied confirmation consumed valid proof';
    END IF;

    v_binding := public.panda_admin_test_confirm_web(v_id,10501,a,proof,5001);
    IF v_binding IS NULL THEN RAISE EXCEPTION 'valid step-up failed'; END IF;
    IF public.panda_admin_test_confirm_web(v_id,10501,a,proof,5001) IS NOT NULL THEN
        RAISE EXCEPTION 'proof replay admitted';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM public.panda_identity_bindings i
        JOIN public.panda_bot_contacts c ON c.binding_id=i.id
        WHERE i.id=v_binding AND i.user_id=v_user AND i.telegram_user_id=5001
          AND c.bot_id=10501 AND i.stage='test' AND c.status='available'
    ) OR (SELECT step_up_used_at FROM public.sessions WHERE session_id=v_session) IS NULL
       OR EXISTS (SELECT FROM public.panda_notification_channels WHERE binding_id=v_binding)
       OR (SELECT count(*) FROM public.sessions WHERE user_id=v_user)<>2 THEN
        RAISE EXCEPTION 'binding, atomic proof consumption, or consent/session isolation failed';
    END IF;
END;
$$;
ROLLBACK;
