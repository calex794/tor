-- Disposable CI databases only. Do not retain fixtures even after success.
BEGIN;
DO $$
DECLARE
    v_epoch bigint;
    v_offset bigint;
    v_bot constant bigint := 10101;
    v_payload bytea[] := ARRAY['a'::bytea,'b'::bytea];
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade','tor_ci') THEN
        RAISE EXCEPTION 'disposable database required';
    END IF;
    INSERT INTO public.panda_poll_streams(bot_id,profile,stage) VALUES (v_bot,'admin','test');
    IF EXISTS (SELECT FROM public.panda_claim_poll(v_bot,'admin','test')) THEN
        RAISE EXCEPTION 'disabled stream claimed';
    END IF;
    UPDATE public.panda_poll_streams SET enabled = true WHERE bot_id = v_bot;
    IF EXISTS (SELECT FROM public.panda_claim_poll(v_bot,'tor','test'))
       OR EXISTS (SELECT FROM public.panda_claim_poll(v_bot,'admin','production')) THEN
        RAISE EXCEPTION 'foreign scope claimed';
    END IF;
    SELECT epoch,poll_offset INTO STRICT v_epoch,v_offset
    FROM public.panda_claim_poll(v_bot,'admin','test');
    IF v_offset <> 0 OR EXISTS (SELECT FROM public.panda_claim_poll(v_bot,'admin','test')) THEN
        RAISE EXCEPTION 'second poller admitted';
    END IF;
    UPDATE public.panda_poll_streams SET lease_until = clock_timestamp() - interval '1 second'
    WHERE bot_id = v_bot;
    SELECT epoch,poll_offset INTO STRICT v_epoch,v_offset
    FROM public.panda_claim_poll(v_bot,'admin','test');
    IF public.panda_commit_poll(v_bot,'admin','test',v_epoch-1,0,ARRAY[8,9]::bigint[],v_payload) IS NOT NULL
       OR public.panda_commit_poll(v_bot,'admin','production',v_epoch,0,ARRAY[8,9]::bigint[],v_payload) IS NOT NULL
       OR public.panda_commit_poll(v_bot,'admin','test',v_epoch,1,ARRAY[8,9]::bigint[],v_payload) IS NOT NULL THEN
        RAISE EXCEPTION 'stale or foreign commit';
    END IF;
    BEGIN
        PERFORM public.panda_commit_poll(v_bot,'admin','test',v_epoch,0,ARRAY[9,8]::bigint[],v_payload);
        RAISE EXCEPTION 'disordered batch accepted';
    EXCEPTION WHEN invalid_parameter_value THEN NULL;
    END;
    INSERT INTO public.panda_inbox(bot_id,update_id,envelope) VALUES (v_bot,9,'collision');
    BEGIN
        PERFORM public.panda_commit_poll(v_bot,'admin','test',v_epoch,0,ARRAY[8,9]::bigint[],v_payload);
        RAISE EXCEPTION 'duplicate accepted';
    EXCEPTION WHEN unique_violation THEN NULL;
    END;
    IF EXISTS (SELECT FROM public.panda_inbox WHERE bot_id = v_bot AND update_id = 8)
       OR (SELECT next_offset FROM public.panda_poll_streams WHERE bot_id = v_bot) <> 0 THEN
        RAISE EXCEPTION 'partial batch or cursor survived rollback';
    END IF;
    INSERT INTO public.panda_inbox(bot_id,update_id,envelope)
    SELECT v_bot,i,'x' FROM generate_series(100,1122) i;
    BEGIN
        PERFORM public.panda_commit_poll(v_bot,'admin','test',v_epoch,0,ARRAY[8,9]::bigint[],v_payload);
        RAISE EXCEPTION 'capacity not enforced';
    EXCEPTION WHEN program_limit_exceeded THEN NULL;
    END;
    DELETE FROM public.panda_inbox WHERE bot_id = v_bot;
    IF public.panda_commit_poll(v_bot,'admin','test',v_epoch,0,ARRAY[8,9]::bigint[],v_payload)
        IS DISTINCT FROM 10 THEN
        RAISE EXCEPTION 'incorrect cursor';
    END IF;
    IF public.panda_commit_poll(v_bot,'admin','test',v_epoch,0,ARRAY[8,9]::bigint[],v_payload)
        IS NOT NULL THEN
        RAISE EXCEPTION 'lost response allowed replay';
    END IF;
    SELECT epoch,poll_offset INTO STRICT v_epoch,v_offset
    FROM public.panda_claim_poll(v_bot,'admin','test');
    IF v_offset <> 10 OR public.panda_commit_poll(v_bot,'admin','test',v_epoch,10,'{}','{}')
        IS DISTINCT FROM 10 OR (SELECT count(*) FROM public.panda_inbox WHERE bot_id = v_bot) <> 2 THEN
        RAISE EXCEPTION 'bad restart or empty poll';
    END IF;
END;
$$;
ROLLBACK;
