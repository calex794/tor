-- AUTH-READ-03a: one current-FREE policy/session predicate.
-- These are invoker functions, not independent publication or storage grants.
-- Caller must join the exact current edition and enforce all hard-denial facts.
CREATE FUNCTION auth_read_guest_extent(
    read_mode TEXT, open_through INTEGER, preview_percent SMALLINT,
    policy_revision BIGINT, chapter_no INTEGER
) RETURNS TEXT
LANGUAGE SQL IMMUTABLE STRICT PARALLEL SAFE
AS $$
    SELECT CASE
        WHEN read_mode NOT IN ('open','login_preview')
          OR open_through<0 OR preview_percent NOT IN (10,20,30,50)
          OR policy_revision<0 OR chapter_no<=0 THEN NULL
        WHEN read_mode='open' OR chapter_no<=open_through THEN 'full'
        ELSE 'excerpt'
    END;
$$;

-- An anonymous FULL decision is valid only for a basic-tier book whose
-- policy permits full guest text. Even an active session cannot override an
-- invalid policy or unknown age tier. Reuse A's live session/account facts.
CREATE FUNCTION auth_read_free_decision(
    read_mode TEXT, open_through INTEGER, preview_percent SMALLINT,
    policy_revision BIGINT, chapter_no INTEGER, age_tier TEXT,
    session_digest BYTEA
) RETURNS TEXT
LANGUAGE SQL STABLE
AS $$
    SELECT CASE
        WHEN extent IS NULL OR age_tier IS NULL
          OR age_tier NOT IN ('basic','adult','pro_adult') THEN NULL
        WHEN extent='full' AND age_tier='basic' THEN 'full_open'
        WHEN session_digest IS NOT NULL AND EXISTS(
            SELECT 1 FROM public.sessions sess
            JOIN public.users acct ON acct.id=sess.user_id
            WHERE sess.token_hash=session_digest AND sess.revoked_at IS NULL
              AND sess.expires_at>now() AND acct.account_state='active'
              AND (age_tier='basic'
                   OR (age_tier='adult' AND acct.adult_enabled)
                   OR (age_tier='pro_adult' AND EXISTS(
                       SELECT 1 FROM public.user_level_grants ag
                       WHERE ag.user_id=acct.id AND ag.level='pro_adult'
                         AND ag.is_active
                   )))
        ) THEN CASE WHEN extent='excerpt' THEN 'full_restricted'
                    ELSE 'full_authenticated' END
        WHEN extent='excerpt' AND age_tier='basic' THEN 'guest_excerpt'
        ELSE NULL
    END
    FROM (SELECT public.auth_read_guest_extent(
        read_mode,open_through,preview_percent,policy_revision,chapter_no
    ) AS extent) policy;
$$;
