-- S060 / INDEXNOW-RESILIENCE-02: automatic backoff; operator-only infinite recovery.
-- Existing provider deadlines, streaks and leases remain unchanged.
ALTER TABLE public.seo_indexnow_sender
    ADD COLUMN dispatch_pending boolean NOT NULL DEFAULT false,
    ADD COLUMN preflight_streak integer NOT NULL DEFAULT 0 CHECK (preflight_streak BETWEEN 0 AND 5),
    ADD COLUMN uncertain_streak integer NOT NULL DEFAULT 0 CHECK (uncertain_streak BETWEEN 0 AND 3),
    ADD COLUMN failure_since timestamptz,
    ADD COLUMN manual_pause_until timestamptz NOT NULL DEFAULT '-infinity',
    ADD COLUMN last_recovered_at timestamptz,
    ADD COLUMN last_recovery_ref text
        CHECK (last_recovery_ref ~ '^[A-Za-z0-9][A-Za-z0-9._-]{2,119}$'),
    ADD CHECK ((last_recovered_at IS NULL) = (last_recovery_ref IS NULL));

-- All senders must be stopped and egress disabled before this maintenance.
-- PostgreSQL cannot inspect a process environment; the privileged operator
-- attests provider clearance. No application role or HTTP route can recover.
CREATE FUNCTION public.seo_indexnow_recover_sender(
    expected_epoch bigint, confirmation text, recovery_ref text
) RETURNS boolean
LANGUAGE plpgsql
SECURITY INVOKER
SET search_path = pg_catalog, public
AS $recovery$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_catalog.pg_roles
        WHERE rolname=current_user AND rolsuper
    ) OR NOT EXISTS (
        SELECT 1 FROM pg_catalog.pg_roles
        WHERE rolname=session_user AND rolsuper
    ) THEN
        RAISE EXCEPTION 'IndexNow recovery requires database operator'
            USING ERRCODE='42501';
    END IF;
    IF expected_epoch IS NULL OR expected_epoch < 0
       OR confirmation IS DISTINCT FROM 'egress-disabled-provider-cleared'
       OR recovery_ref IS NULL OR recovery_ref !~ '^[A-Za-z0-9][A-Za-z0-9._-]{2,119}$'
    THEN
        RAISE EXCEPTION 'Invalid IndexNow recovery confirmation'
            USING ERRCODE='22023';
    END IF;
    UPDATE public.seo_indexnow_sender
    SET dispatch_pending=false,
        lease_epoch=lease_epoch+1,
        lease_until=NULL,
        next_attempt_at=GREATEST(
            CASE WHEN next_attempt_at='infinity'::timestamptz
                 THEN clock_timestamp() ELSE next_attempt_at END,
            manual_pause_until,clock_timestamp()+interval '1 hour'),
        last_recovered_at=clock_timestamp(),
        last_recovery_ref=recovery_ref
    WHERE singleton AND lease_epoch=expected_epoch
      AND (lease_until IS NULL OR lease_until<=clock_timestamp())
      AND next_attempt_at='infinity'::timestamptz;
    IF NOT FOUND THEN
        RETURN false;
    END IF;
    RAISE LOG 'IndexNow operator recovery: prior epoch %, reference %',
        expected_epoch, recovery_ref;
    RETURN true;
END;
$recovery$;
REVOKE ALL ON FUNCTION public.seo_indexnow_recover_sender(bigint,text,text) FROM PUBLIC;
