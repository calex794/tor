-- F/I. HMAC over the current login binding and live epoch only.
-- One ephemeral lookup per active session. Never copy it to a rollup.
CREATE TABLE public.flow_reading_live (
    link bytea PRIMARY KEY CHECK (octet_length(link)=32),
    sid bigint UNIQUE NOT NULL REFERENCES public.flow_reading_sessions ON DELETE CASCADE,
    reject_through bigint NOT NULL,
    unlink_at bigint
);
CREATE INDEX flow_reading_unlink ON public.flow_reading_live(unlink_at,sid)
    WHERE unlink_at IS NOT NULL;
CREATE INDEX flow_reading_edition_grant ON public.flow_reading_grants(sid,edition,ordinal DESC);

CREATE FUNCTION public.flow_reading_unlink() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    UPDATE public.flow_reading_live
       SET unlink_at=NEW.closed_at+120, reject_through=NEW.closed_at
     WHERE sid=NEW.sid;
    RETURN NEW;
END $$;
CREATE TRIGGER flow_reading_closed AFTER UPDATE OF closed_at ON public.flow_reading_sessions
    FOR EACH ROW WHEN (OLD.closed_at IS NULL AND NEW.closed_at IS NOT NULL)
    EXECUTE FUNCTION public.flow_reading_unlink();

-- Preserve the existing function identity, execution privileges, publication
-- checks, slot budget and signing lifetime. Do not edit an applied migration.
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
    -- Deliberately narrow: public, unrestricted BASIC / FREE plaintext.
    -- Pin the PK lookup independently of catalogue statistics. PostgreSQL
    -- must never evaluate the guest policy across a million unrelated books.
    -- The joins below still recheck the full locked publication chain.
    PERFORM 1 FROM public.sessions s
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
