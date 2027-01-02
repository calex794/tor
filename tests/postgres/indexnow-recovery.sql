-- Disposable fresh/upgrade databases only; all mutations rolled back.
BEGIN;
DO $test$
DECLARE
    epoch bigint;
    manual_until timestamptz := clock_timestamp()+interval '2 hours';
    finite_until timestamptz := clock_timestamp()+interval '3 hours';
BEGIN
    IF current_database() NOT IN ('tor_migrations_fresh','tor_migrations_upgrade') THEN
        RAISE EXCEPTION 'IndexNow recovery fixture requires disposable migrations database';
    END IF;
    IF EXISTS (SELECT 1 FROM seo_indexnow_sender WHERE dispatch_pending OR last_recovered_at IS NOT NULL) THEN
        RAISE EXCEPTION 'New recovery state must default to no pending dispatch';
    END IF;
    UPDATE seo_indexnow_sender
    SET dispatch_pending=true, lease_epoch=lease_epoch+1,
        lease_until=clock_timestamp()+interval '60 seconds',
        next_attempt_at='infinity', manual_pause_until=manual_until,
        rate_limit_streak=4
    WHERE singleton RETURNING lease_epoch INTO epoch;
    IF seo_indexnow_recover_sender(epoch,'egress-disabled-provider-cleared','CI-RECOVERY') THEN
        RAISE EXCEPTION 'Live lease must block recovery';
    END IF;
    UPDATE seo_indexnow_sender SET lease_until=clock_timestamp()-interval '1 second' WHERE singleton;
    IF seo_indexnow_recover_sender(epoch-1,'egress-disabled-provider-cleared','CI-RECOVERY') THEN
        RAISE EXCEPTION 'Stale epoch must block recovery';
    END IF;
    BEGIN
        PERFORM seo_indexnow_recover_sender(epoch,'incorrect','CI-RECOVERY');
        RAISE EXCEPTION 'Missing confirmation accepted';
    EXCEPTION WHEN invalid_parameter_value THEN NULL;
    END;
    IF NOT seo_indexnow_recover_sender(epoch,'egress-disabled-provider-cleared','CI-RECOVERY') THEN
        RAISE EXCEPTION 'Confirmed indefinite recovery failed';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM seo_indexnow_sender WHERE singleton AND NOT dispatch_pending
        AND lease_epoch=epoch+1 AND lease_until IS NULL AND next_attempt_at=manual_until
        AND rate_limit_streak=4 AND last_recovered_at IS NOT NULL
        AND last_recovery_ref='CI-RECOVERY'
    ) THEN
        RAISE EXCEPTION 'Recovery lost manual pause, fencing or audit';
    END IF;
    IF seo_indexnow_recover_sender(epoch+1,'egress-disabled-provider-cleared','CI-REPLAY') THEN
        RAISE EXCEPTION 'Finite cooldown must never be shortened';
    END IF;
    UPDATE seo_indexnow_sender SET dispatch_pending=true,next_attempt_at=finite_until WHERE singleton;
    IF seo_indexnow_recover_sender(epoch+1,'egress-disabled-provider-cleared','CI-UNCERTAIN') THEN
        RAISE EXCEPTION 'Ordinary uncertainty must recover automatically, not manually';
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM seo_indexnow_sender WHERE singleton AND dispatch_pending
        AND next_attempt_at=finite_until AND lease_epoch=epoch+1 AND rate_limit_streak=4
    ) THEN
        RAISE EXCEPTION 'Recovery shortened existing finite provider restriction';
    END IF;
END;
$test$;

-- Even an explicit EXECUTE grant cannot bypass the operator-role check.
GRANT EXECUTE ON FUNCTION public.seo_indexnow_recover_sender(bigint,text,text) TO pg_read_all_data;
SET LOCAL ROLE pg_read_all_data;
DO $test$
BEGIN
    PERFORM public.seo_indexnow_recover_sender(1,'egress-disabled-provider-cleared','CI-DENY');
    RAISE EXCEPTION 'Non-operator recovery accepted';
EXCEPTION WHEN insufficient_privilege THEN NULL;
END;
$test$;
RESET ROLE;
ROLLBACK;
