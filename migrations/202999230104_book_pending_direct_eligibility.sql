-- STATE-02 / #2172: direct current-edition operations differ from discovery.
-- Caller supplies current Book facts and still enforces active visibility,
-- hard restrictions, age, session, edition and ACL.
-- Never use for discovery, SEO, release or new Layer terms.
-- An unverified legacy pending flag on a draft is not public authority.
CREATE FUNCTION tor_book_direct_current_eligible(
    p_book_id BIGINT,
    p_visibility TEXT,
    p_lifecycle TEXT,
    p_revision BIGINT,
    p_owner_id BIGINT
) RETURNS BOOLEAN
LANGUAGE sql STABLE
SET search_path = pg_catalog,public,pg_temp
AS $$
    SELECT CASE
        WHEN p_lifecycle='pending_deletion' THEN
            p_visibility IN ('draft','public')
            AND EXISTS (
                SELECT 1 FROM public.book_ordinary_deletion_requests r
                WHERE r.book_id=p_book_id
                  AND r.request_revision=p_revision
                  AND r.owner_user_id=p_owner_id
                  AND r.previous_visibility='public'
                  AND NOT EXISTS (
                      SELECT 1 FROM public.book_ordinary_deletion_decisions d
                      WHERE d.book_id=r.book_id AND d.request_revision=r.request_revision
                  )
                  AND NOT EXISTS (
                      SELECT 1 FROM public.book_ordinary_deletion_cancellations w
                      WHERE w.book_id=r.book_id AND w.request_revision=r.request_revision
                  )
            )
        WHEN p_lifecycle IN ('in_progress','completed','abandoned','on_hiatus')
            THEN p_visibility='public'
        ELSE FALSE
    END
$$;

COMMENT ON FUNCTION tor_book_direct_current_eligible(BIGINT,TEXT,TEXT,BIGINT,BIGINT) IS
    'Book publication/removal gate only; not a reader grant, discovery gate or complete checkout policy';
