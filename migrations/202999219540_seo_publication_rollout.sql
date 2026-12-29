-- S060: keep the delivery cursor and sitemap selection separate.
ALTER TABLE seo_chapter_sweep_checkpoint
    ADD COLUMN publication_at TIMESTAMPTZ,
    ADD COLUMN publication_id UUID,
    ADD CONSTRAINT seo_publication_cursor_pair CHECK (
        (publication_at IS NULL) = (publication_id IS NULL)
    );

-- No row until explicit adoption of an existing, operator-approved renderer.
-- Book URLs always derive from live PostgreSQL state.
CREATE TABLE seo_chapter_rollout (
    singleton BOOLEAN PRIMARY KEY DEFAULT true CHECK (singleton),
    revision BIGINT NOT NULL CHECK (revision >= 0),
    active_generation BIGINT NOT NULL CHECK (active_generation > 0),
    previous_generation BIGINT CHECK (
        previous_generation > 0 AND previous_generation <> active_generation
    )
);
CREATE TABLE seo_chapter_rollout_audit (
    revision BIGINT PRIMARY KEY CHECK (revision > 0),
    actor_id BIGINT NOT NULL CHECK (actor_id > 0),
    operation TEXT NOT NULL CHECK (operation IN ('activate','rollback')),
    old_generation BIGINT NOT NULL CHECK (old_generation > 0),
    new_generation BIGINT NOT NULL CHECK (new_generation > 0),
    verified_count BIGINT NOT NULL CHECK (verified_count > 0),
    changed_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE FUNCTION seo_rollout_audit_immutable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'SEO rollout audit is append-only' USING ERRCODE = '23514';
END;
$$;
CREATE TRIGGER seo_rollout_audit_no_mutation
    BEFORE UPDATE OR DELETE OR TRUNCATE ON seo_chapter_rollout_audit
    FOR EACH STATEMENT EXECUTE FUNCTION seo_rollout_audit_immutable();
