-- AUTH-READ-04c2b2: rebuildable SEO cursor, separate from delivery evidence.
-- At most one lease per trusted renderer generation. No content or ACL.
CREATE TABLE seo_chapter_sweep_checkpoint (
    render_generation BIGINT PRIMARY KEY CHECK (render_generation>0),
    after_chapter_id BIGINT NOT NULL DEFAULT 0 CHECK (after_chapter_id>=0),
    through_chapter_id BIGINT NOT NULL CHECK (through_chapter_id>=after_chapter_id),
    lease_epoch BIGINT NOT NULL CHECK (lease_epoch>0),
    lease_until TIMESTAMPTZ,
    next_step_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
