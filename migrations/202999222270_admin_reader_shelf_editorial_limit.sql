-- ADMIN-REDESIGN 06c / F: one revision for chapter-end editorial capacity
-- and organic quotas. Prior revisions acquire the newly approved default 1.
-- Existing writers retain their privileges and preserve the new value.
-- Constant default is metadata-only in PostgreSQL 18; the singleton and
-- bounded administrative audit remain guarded. No historical migration edits.
ALTER TABLE public.rec_shelf_share_policy
    ADD COLUMN editorial_limit smallint NOT NULL DEFAULT 1
        CHECK (editorial_limit BETWEEN 0 AND 4);
ALTER TABLE public.rec_shelf_share_policy_audit
    ADD COLUMN editorial_limit smallint NOT NULL DEFAULT 1
        CHECK (editorial_limit BETWEEN 0 AND 4);

CREATE OR REPLACE FUNCTION public.rec_shelf_share_audit_update() RETURNS trigger
LANGUAGE plpgsql SET search_path=pg_catalog,public AS $$
BEGIN
    INSERT INTO public.rec_shelf_share_policy_audit
        (revision,author_pct,teammate_pct,other_authors_pct,
         no_team_author_pct,no_team_other_authors_pct,editorial_limit,actor_user_id,action,changed_at)
    VALUES(NEW.revision,NEW.author_pct,NEW.teammate_pct,NEW.other_authors_pct,
           NEW.no_team_author_pct,NEW.no_team_other_authors_pct,NEW.editorial_limit,NEW.updated_by,
           'set',NEW.updated_at);
    RETURN NULL;
END $$;

CREATE FUNCTION public.rec_shelf_share_update_with_limit(
    p_expected_revision bigint,
    p_author_pct integer,
    p_teammate_pct integer,
    p_other_authors_pct integer,
    p_no_team_author_pct integer,
    p_no_team_other_authors_pct integer,
    p_editorial_limit integer
) RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,public AS $$
DECLARE actor bigint; next_revision bigint;
BEGIN
    actor := public.rec_shelf_share_administrator();
    IF p_expected_revision IS NULL OR p_expected_revision < 1
       OR p_author_pct IS NULL OR p_author_pct NOT BETWEEN 0 AND 100
       OR p_teammate_pct IS NULL OR p_teammate_pct NOT BETWEEN 0 AND 100
       OR p_other_authors_pct IS NULL OR p_other_authors_pct NOT BETWEEN 0 AND 100
       OR p_no_team_author_pct IS NULL OR p_no_team_author_pct NOT BETWEEN 0 AND 100
       OR p_no_team_other_authors_pct IS NULL
       OR p_no_team_other_authors_pct NOT BETWEEN 0 AND 100
       OR p_author_pct::bigint + p_teammate_pct + p_other_authors_pct <> 100
       OR p_no_team_author_pct::bigint + p_no_team_other_authors_pct <> 100
       OR (p_editorial_limit IS NOT NULL AND p_editorial_limit NOT BETWEEN 0 AND 4) THEN
        RAISE EXCEPTION 'invalid recommendation policy shares'
            USING ERRCODE='22023';
    END IF;
    UPDATE public.rec_shelf_share_policy
       SET revision=revision+1,
           author_pct=p_author_pct,teammate_pct=p_teammate_pct,
           other_authors_pct=p_other_authors_pct,
           no_team_author_pct=p_no_team_author_pct,
           no_team_other_authors_pct=p_no_team_other_authors_pct,
           editorial_limit=COALESCE(p_editorial_limit,editorial_limit),
           updated_by=actor,updated_at=clock_timestamp()
     WHERE singleton AND revision=p_expected_revision
     RETURNING revision INTO next_revision;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'stale recommendation policy revision'
            USING ERRCODE='P4090';
    END IF;
    RETURN next_revision;
END $$;


-- Keep the existing six-argument API compatible. NULL preserves the
-- current limit inside the same CAS, even when an older release writes.
CREATE OR REPLACE FUNCTION public.rec_shelf_share_update(
    p_expected_revision bigint,
    p_author_pct integer,
    p_teammate_pct integer,
    p_other_authors_pct integer,
    p_no_team_author_pct integer,
    p_no_team_other_authors_pct integer
) RETURNS bigint
LANGUAGE SQL SECURITY DEFINER SET search_path=pg_catalog,public AS $$
    SELECT public.rec_shelf_share_update_with_limit(
        p_expected_revision,p_author_pct,p_teammate_pct,p_other_authors_pct,
        p_no_team_author_pct,p_no_team_other_authors_pct,NULL::integer)
$$;

REVOKE ALL ON FUNCTION
    public.rec_shelf_share_update_with_limit(bigint,integer,integer,integer,integer,integer,integer)
    FROM PUBLIC;
DO $rec_shelf_limit_grants$
BEGIN
    IF EXISTS(SELECT 1 FROM pg_catalog.pg_roles WHERE rolname='tor_app') THEN
        GRANT EXECUTE ON FUNCTION
            public.rec_shelf_share_update_with_limit(bigint,integer,integer,integer,integer,integer,integer)
            TO tor_app;
    END IF;
END $rec_shelf_limit_grants$;

COMMENT ON COLUMN public.rec_shelf_share_policy.editorial_limit IS
    'Maximum editorial positions (0..4) within the existing five-card free-chapter shelf';
COMMENT ON COLUMN public.rec_shelf_share_policy_audit.editorial_limit IS
    'Editorial capacity at this revision; historical pre-cap rows use the approved default 1';
