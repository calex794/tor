-- HOME-PERF-23a: real installed E1 schema, fresh and upgraded PG18.
-- The entire fixture is rolled back; never run against live data.
BEGIN;
DO $home_epoch_smoke$
DECLARE
    bid bigint;
    actor bigint;
    cid bigint;
    before_revision bigint;
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade') THEN
        RAISE EXCEPTION 'wrong epoch smoke database';
    END IF;
    IF (SELECT count(*) FROM public.home_rank_epoch) <> 1
       OR (SELECT revision FROM public.home_rank_epoch WHERE singleton) <= 0 THEN
        RAISE EXCEPTION 'invalid initial epoch';
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        IF NOT has_table_privilege('tor_app','public.home_rank_epoch','SELECT')
           OR has_table_privilege('tor_app','public.home_rank_epoch','INSERT,UPDATE,DELETE,TRUNCATE,TRIGGER,REFERENCES')
           OR has_function_privilege('tor_app','public.home_rank_bump()','EXECUTE')
           OR has_function_privilege('tor_app','public.home_rank_books_changed()','EXECUTE')
           OR has_function_privilege('tor_app','public.home_rank_audiences_changed()','EXECUTE')
           OR has_function_privilege('tor_app','public.home_rank_campaigns_changed()','EXECUTE') THEN
            RAISE EXCEPTION 'invalid home epoch privileges';
        END IF;
    END IF;

    INSERT INTO users(email_normalized,display_name,password_hash)
    VALUES ('home-epoch-smoke@example.invalid','Epoch fixture','$argon2id$fixture')
    RETURNING id INTO actor;
    INSERT INTO sessions(token_hash,user_id,expires_at)
    VALUES (decode(repeat('a8',32),'hex'),actor,now()+interval '1 day');
    INSERT INTO account_roles(user_id,role) VALUES(actor,'administrator');

    SELECT revision INTO STRICT before_revision FROM public.home_rank_epoch WHERE singleton;
    INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
    VALUES ('ci:home-epoch:1','ru','Epoch fixture','public',actor,'basic')
    RETURNING id INTO bid;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <= before_revision THEN
        RAISE EXCEPTION 'book insert did not invalidate';
    END IF;

    SELECT revision INTO STRICT before_revision FROM public.home_rank_epoch WHERE singleton;
    UPDATE books SET title=title||' edited' WHERE id=bid;
    UPDATE books SET created_at=created_at WHERE id=bid;
    UPDATE books SET title='empty' WHERE id=-1;
    INSERT INTO books(source_identity,target_language,title,visibility,access_level)
    SELECT 'ci:home-epoch:empty','ru','Empty','public','basic' WHERE false;
    DELETE FROM books WHERE id=-1;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision THEN
        RAISE EXCEPTION 'metadata/no-op/empty update invalidated index';
    END IF;
    UPDATE books SET created_at=created_at+interval '1 second' WHERE id=bid;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision+1 THEN
        RAISE EXCEPTION 'created_at did not invalidate exactly once';
    END IF;

    SELECT revision INTO STRICT before_revision FROM public.home_rank_epoch WHERE singleton;
    BEGIN
        UPDATE books SET admin_hold=true WHERE id=bid;
        IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <= before_revision THEN
            RAISE EXCEPTION 'hold did not invalidate';
        END IF;
        RAISE EXCEPTION 'intentional epoch rollback' USING ERRCODE='PZ001';
    EXCEPTION WHEN SQLSTATE 'PZ001' THEN
        NULL;
    END;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision
       OR (SELECT admin_hold FROM books WHERE id=bid) THEN
        RAISE EXCEPTION 'epoch or source escaped rollback';
    END IF;

    SELECT revision INTO STRICT before_revision FROM public.home_rank_epoch WHERE singleton;
    INSERT INTO book_recommendation_audiences(book_id,audience) VALUES(bid,'general')
    ON CONFLICT(book_id) DO UPDATE SET audience=excluded.audience;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision+1 THEN
        RAISE EXCEPTION 'new audience upsert did not invalidate once';
    END IF;
    SELECT revision INTO STRICT before_revision FROM public.home_rank_epoch WHERE singleton;
    -- Match the real recommendation_policy.rs write, including its CAS revision.
    INSERT INTO book_recommendation_audiences(book_id,audience,revision)
    VALUES(bid,'general',2) ON CONFLICT(book_id) DO UPDATE
    SET audience=excluded.audience,revision=excluded.revision,updated_at=now();
    INSERT INTO book_recommendation_audiences(book_id,audience)
    VALUES(bid,'adult') ON CONFLICT(book_id) DO NOTHING;
    INSERT INTO book_recommendation_audiences(book_id,audience)
    SELECT bid,'adult' WHERE false;
    DELETE FROM book_recommendation_audiences WHERE book_id=-1;
    UPDATE book_recommendation_audiences SET audience=audience WHERE book_id=bid;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision THEN
        RAISE EXCEPTION 'audience no-op invalidated index';
    END IF;
    INSERT INTO book_recommendation_audiences(book_id,audience,revision)
    VALUES(bid,'adult',3) ON CONFLICT(book_id) DO UPDATE
    SET audience=excluded.audience,revision=excluded.revision,updated_at=now();
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision+1 THEN
        RAISE EXCEPTION 'audience change upsert did not invalidate exactly once';
    END IF;
    UPDATE book_recommendation_audiences SET audience='general' WHERE book_id=bid;
    DELETE FROM book_recommendation_audiences WHERE book_id=bid;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision+3 THEN
        RAISE EXCEPTION 'audience update/delete did not invalidate exactly once each';
    END IF;

    PERFORM set_config('tor.editorial_session',repeat('a8',32),true);
    INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
    VALUES(bid,'home_promo_strip','active',now()-interval '1 hour',now()+interval '1 day',50,2,actor)
    RETURNING id INTO cid;
    SELECT revision INTO STRICT before_revision FROM public.home_rank_epoch WHERE singleton;
    INSERT INTO editorial_campaigns(book_id,slot,status,starts_at,ends_at,priority,revision,created_by)
    SELECT bid,'home_promo_strip','active',now(),now()+interval '1 day',50,1,actor
    WHERE false;
    DELETE FROM editorial_campaigns WHERE id=-1;
    UPDATE editorial_campaigns SET daily_view_target=500,revision=revision+1,updated_at=now()
    WHERE id=cid;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision THEN
        RAISE EXCEPTION 'live campaign receipt invalidated numeric index';
    END IF;
    UPDATE editorial_campaigns SET priority=20,revision=revision+1,updated_at=now()
    WHERE id=cid;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision+1 THEN
        RAISE EXCEPTION 'campaign priority did not invalidate';
    END IF;
    UPDATE editorial_campaigns SET ends_at=ends_at+interval '1 hour',revision=revision+1,updated_at=now()
    WHERE id=cid;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision+2 THEN
        RAISE EXCEPTION 'campaign time boundary did not invalidate';
    END IF;
    UPDATE editorial_campaigns SET status='paused',revision=revision+1,updated_at=now()
    WHERE id=cid;
    IF (SELECT revision FROM public.home_rank_epoch WHERE singleton) <> before_revision+3 THEN
        RAISE EXCEPTION 'campaign pause did not invalidate';
    END IF;
END
$home_epoch_smoke$;
ROLLBACK;
\echo HOME_RANK_E1_SCHEMA_AND_ROLLBACK_PASS
