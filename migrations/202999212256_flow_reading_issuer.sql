-- F/I. Only newly issued sessions occupy slots. Old test/upgrade rows
-- remain valid. Closed slots are released by the existing bounded TTL sweep.
ALTER TABLE public.flow_reading_sessions ADD COLUMN issuance_slot integer
    CHECK (issuance_slot BETWEEN 0 AND 262143);
CREATE UNIQUE INDEX flow_reading_issuance_slot
    ON public.flow_reading_sessions(issuance_slot) WHERE issuance_slot IS NOT NULL;

-- Keep direct grant/session INSERT privileges revoked. The application
-- authenticates the render offer or predecessor HMAC before calling this
-- function. Never persist login or account data in FLOW. Status codes:
-- 1 committed candidate, 0 denied, -1 no capacity, -2 expired.
CREATE FUNCTION public.flow_reading_issue(
    p_sid bigint, p_epoch bigint, p_edition bigint, p_login bytea,
    p_prior bytea, p_digest bytea, p_key bigint, p_issued bigint, p_expires bigint
) RETURNS integer
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    t bigint;
    started bigint;
    n integer;
    attempt integer;
BEGIN
    IF p_sid IS NULL OR p_sid <= 0 OR p_epoch IS NULL OR p_edition IS NULL
       OR p_digest IS NULL OR p_login IS NULL OR octet_length(p_login) <> 32
       OR p_key IS NULL OR p_issued IS NULL OR p_expires IS NULL THEN
        RETURN 0;
    END IF;
    -- Deliberately narrow: public, unrestricted BASIC / FREE plaintext.
    -- A valid old render alone cannot renew access after republication.
    PERFORM 1 FROM public.sessions s
      JOIN public.users u ON u.id=s.user_id
      JOIN public.chapter_versions v ON v.id=p_edition
      JOIN public.chapters c ON c.id=v.chapter_id
      JOIN public.chapter_publications p ON p.chapter_id=c.id AND p.version_id=v.id
      JOIN public.books b ON b.id=c.book_id
     WHERE s.token_hash=p_login AND s.revoked_at IS NULL AND s.expires_at>clock_timestamp()
       AND u.account_state='active' AND b.access_level='basic'
       AND b.visibility='public' AND b.visibility_status='active'
       AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
       AND NOT b.admin_hold AND NOT b.is_deleted
       AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
       AND NOT c.admin_hold AND NOT c.is_deleted
       AND (c.reader_released_at IS NULL OR c.reader_released_at<=clock_timestamp())
       AND public.auth_read_guest_extent(b.guest_read_mode,b.guest_open_through_chapter_no,
           b.guest_preview_percent,b.guest_policy_revision,c.chapter_no)='full'
       AND length(v.body_markdown)>0
     FOR SHARE OF s,u,b,c,p,v;
    IF NOT FOUND THEN RETURN 0; END IF;
    t := floor(extract(epoch FROM clock_timestamp()))::bigint;
    IF NOT EXISTS (SELECT 1 FROM public.flow_observation_epochs
                   WHERE epoch=p_epoch AND NOT retired AND lease_until_ms>t*1000
                     AND confirmed_ms>=t*1000-120000) THEN
        RETURN 0;
    END IF;
    IF p_prior IS NULL THEN
        started := p_issued;
        n := 1;
    ELSE
        SELECT s.started_at,g.ordinal INTO started,n
          FROM public.flow_reading_sessions s
          JOIN public.flow_reading_grants g ON g.sid=s.sid
         WHERE s.sid=p_sid AND s.epoch=p_epoch AND s.issuance_slot IS NOT NULL
           AND s.closed_at IS NULL AND s.due_at>t AND s.last_seen<=t
           AND g.digest=p_prior AND g.edition=p_edition
           AND g.issued_at<=t AND g.expires_at>t
           AND NOT EXISTS (SELECT 1 FROM public.flow_reading_grants newer
                            WHERE newer.sid=s.sid AND newer.ordinal>g.ordinal)
         FOR UPDATE OF s;
        IF NOT FOUND THEN RETURN -2; END IF;
        IF p_prior=p_digest THEN RETURN 1; END IF;
        n := n+1;
        IF n>1024 THEN RETURN -1; END IF;
    END IF;
    IF p_issued NOT BETWEEN t-2 AND t OR p_expires<=t
       OR p_expires<>least(p_issued+900,started+86400) THEN
        RETURN -2;
    END IF;
    IF p_prior IS NULL THEN
        -- At most 32 unique-index probes even under saturation. No count,
        -- global lock, or scan proportional to retained session count.
        FOR attempt IN 0..31 LOOP
            INSERT INTO public.flow_reading_sessions
                (sid,epoch,started_at,last_seen,issuance_slot)
            VALUES (p_sid,p_epoch,started,started,
                    ((p_sid%262144 + attempt*7919)%262144)::integer)
            ON CONFLICT DO NOTHING;
            EXIT WHEN FOUND;
            IF attempt=31 THEN RETURN -1; END IF;
        END LOOP;
    END IF;
    INSERT INTO public.flow_reading_grants
        (digest,sid,ordinal,edition,key_id,issued_at,expires_at)
    VALUES (p_digest,p_sid,n,p_edition,p_key,p_issued,p_expires);
    RETURN 1;
END $$;

-- Withdrawal erases detail, including receipts via CASCADE. Leave an
-- empty closed parent to prevent replay of a still-valid render offer.
CREATE FUNCTION public.flow_reading_forget(p_digest bytea) RETURNS boolean
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    target bigint;
BEGIN
    SELECT s.sid INTO target FROM public.flow_reading_sessions s
      JOIN public.flow_reading_grants g ON g.sid=s.sid
     WHERE g.digest=p_digest AND s.issuance_slot IS NOT NULL FOR UPDATE OF s;
    IF NOT FOUND THEN RETURN false; END IF;
    UPDATE public.flow_reading_sessions
       SET closed_at=coalesce(closed_at,greatest(last_seen,
                        floor(extract(epoch FROM clock_timestamp()))::bigint))
     WHERE sid=target;
    DELETE FROM public.flow_reading_grants WHERE sid=target;
    DELETE FROM public.flow_reading_time WHERE sid=target;
    DELETE FROM public.flow_reading_editions WHERE sid=target;
    RETURN true;
END $$;

REVOKE ALL ON FUNCTION public.flow_reading_issue(bigint,bigint,bigint,bytea,bytea,bytea,bigint,bigint,bigint) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.flow_reading_forget(bytea) FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        GRANT EXECUTE ON FUNCTION public.flow_reading_issue(bigint,bigint,bigint,bytea,bytea,bytea,bigint,bigint,bigint) TO tor_app;
        GRANT EXECUTE ON FUNCTION public.flow_reading_forget(bytea) TO tor_app;
    END IF;
END $$;
