-- F-12 / S046: authenticated current BASIC/FREE delivery, including login-preview policy.
-- One authority predicate for issue, renewal and new evidence. It does not
-- authorize delivery or a historical edition. The application must first
-- obtain its signed render/confirmed-delivery offer.
CREATE FUNCTION public.flow_reading_current_free(p_edition bigint,p_login bytea)
RETURNS boolean
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    plaintext boolean;
    bodyless boolean;
BEGIN
    IF p_edition IS NULL OR p_edition<=0 OR p_login IS NULL
       OR octet_length(p_login)<>32 THEN RETURN false; END IF;
    -- The exact book PK fence is retained from the accepted million-book plan.
    SELECT coalesce(octet_length(v.body_markdown)>0,false),v.body_markdown IS NULL
      INTO plaintext,bodyless
      FROM public.sessions s
      JOIN public.users u ON u.id=s.user_id
      JOIN public.chapter_versions v ON v.id=p_edition
      JOIN public.chapters c ON c.id=v.chapter_id
      JOIN public.chapter_publications p ON p.chapter_id=c.id AND p.version_id=v.id
      JOIN public.books b ON b.id=c.book_id
     WHERE b.id=(SELECT target.book_id FROM public.chapter_versions ver
                   JOIN public.chapters target ON target.id=ver.chapter_id
                   WHERE ver.id=p_edition)
       AND s.token_hash=p_login AND s.revoked_at IS NULL AND s.expires_at>clock_timestamp()
       AND u.account_state='active' AND b.access_level='basic'
       AND b.visibility='public' AND b.visibility_status='active'
       AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
       AND NOT b.admin_hold AND NOT b.is_deleted
       AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
       AND NOT c.admin_hold AND NOT c.is_deleted
       AND (c.reader_released_at IS NULL OR c.reader_released_at<=clock_timestamp())
       -- The current C authority distinguishes full text after login
       -- from an anonymous excerpt. The exact live BASIC session is
       -- already required above; no new age-tier authority is introduced.
       AND public.auth_read_free_decision(b.guest_read_mode,b.guest_open_through_chapter_no,
           b.guest_preview_percent,b.guest_policy_revision,c.chapter_no,b.access_level,
           p_login) IN ('full_open','full_restricted')
     FOR SHARE OF s,u,b,c,p,v;
    IF NOT FOUND THEN RETURN false; END IF;
    IF plaintext THEN RETURN true; END IF;
    IF NOT bodyless THEN RETURN false; END IF;
    -- The current encrypted C source requires the matching attached object,
    -- release and reader manifest. Never accept a bodyless shell by itself,
    -- a staged object, ambiguous legacy storage, or a stale publication.
    PERFORM 1 FROM public.chapter_versions v
      JOIN public.storage_objects o ON o.id=v.storage_object_id
        AND o.plaintext_sha256=v.content_sha256
      JOIN public.chapter_encrypted_release_events released
        ON released.chapter_id=v.chapter_id AND released.version_id=v.id
        AND released.storage_object_id=o.id
      JOIN public.chapter_reader_manifests m
        ON m.chapter_id=v.chapter_id AND m.version_id=v.id
        AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
     WHERE v.id=p_edition AND v.body_markdown IS NULL
       AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
       AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
       AND NOT EXISTS (SELECT 1 FROM public.free_chapter_storage_objects f
                         WHERE f.chapter_id=v.chapter_id AND f.version_id=v.id)
       AND NOT EXISTS (SELECT 1 FROM public.free_edition_active_storage a
                         WHERE a.chapter_id=v.chapter_id AND a.version_id=v.id)
     FOR SHARE OF o,released,m;
    RETURN FOUND;
END $$;
REVOKE ALL ON FUNCTION public.flow_reading_current_free(bigint,bytea) FROM PUBLIC;
-- Match the existing issuer migrations: donor/fresh schema verification
-- can run without application roles. Never grant this function to PUBLIC.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        GRANT EXECUTE ON FUNCTION public.flow_reading_current_free(bigint,bytea) TO tor_app;
    END IF;
END $$;

CREATE OR REPLACE FUNCTION public.flow_reading_issue(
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
    IF NOT public.flow_reading_current_free(p_edition,p_login) THEN RETURN 0; END IF;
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
        -- The parent lock serializes tabs. Each edition has its own
        -- grant and receipt set, while ordinals are session-wide.
        SELECT s.started_at INTO started
          FROM public.flow_reading_sessions s
          JOIN public.flow_reading_grants g ON g.sid=s.sid
         WHERE s.sid=p_sid AND s.epoch=p_epoch AND s.issuance_slot IS NOT NULL
           AND s.closed_at IS NULL AND s.due_at>t AND s.last_seen<=t
           AND g.digest=p_prior AND g.issued_at<=t
           AND (p_prior<>p_digest OR (g.edition=p_edition AND g.expires_at>t))
         FOR UPDATE OF s;
        IF NOT FOUND THEN RETURN -2; END IF;
        IF p_prior=p_digest THEN RETURN 1; END IF;
        SELECT max(ordinal)+1 INTO n FROM public.flow_reading_grants WHERE sid=p_sid;
        IF n>1024 THEN RETURN -1; END IF;
        IF NOT EXISTS (SELECT 1 FROM public.flow_reading_grants
                        WHERE sid=p_sid AND edition=p_edition)
           AND (SELECT count(DISTINCT edition) FROM public.flow_reading_grants
                 WHERE sid=p_sid)>=512 THEN
            RETURN -1;
        END IF;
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
