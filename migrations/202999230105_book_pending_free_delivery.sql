-- STATE-02 / #2172: a verified pending-removal FREE edition can be
-- read only through a live session and same-origin transport.
-- This is NOT a publication, discovery, SEO, saved pin or Layer grant.
-- Callers still join the exact edition and enforce book/chapter hard denials.
-- Keep the pre-existing public-visibility legacy unlisting contract; a
-- previously private draft with an unverified pending flag is never opened.
CREATE FUNCTION tor_book_current_free_decision(
    p_book_id BIGINT,
    p_visibility TEXT,
    p_lifecycle TEXT,
    p_revision BIGINT,
    p_owner_id BIGINT,
    p_session_digest BYTEA,
    p_auth_decision TEXT
) RETURNS TEXT
LANGUAGE sql STABLE
SET search_path = pg_catalog,public,pg_temp
AS $$
    SELECT CASE
        WHEN p_lifecycle='ordinary_deleted' THEN NULL
        WHEN p_lifecycle='pending_deletion'
          AND public.tor_book_direct_current_eligible(
              p_book_id,p_visibility,p_lifecycle,p_revision,p_owner_id
          ) THEN CASE
              WHEN p_auth_decision IN ('full_open','full_authenticated','full_restricted')
                AND EXISTS (
                    SELECT 1 FROM public.sessions s
                    JOIN public.users u ON u.id=s.user_id
                    WHERE s.token_hash=p_session_digest AND s.revoked_at IS NULL
                      AND s.expires_at>now() AND u.account_state='active'
                ) THEN 'full_restricted'
              ELSE NULL
          END
        WHEN p_visibility='public' THEN p_auth_decision
        ELSE NULL
    END
$$;

COMMENT ON FUNCTION tor_book_current_free_decision(BIGINT,TEXT,TEXT,BIGINT,BIGINT,BYTEA,TEXT) IS
    'Current FREE direct read transport gate; verified pending removal requires live session and same-origin source';
