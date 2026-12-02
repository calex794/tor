-- AUTH-READ: bound expiry cleanup across all renderer generations.
-- Evidence is rebuildable metadata, not content or retention authority.
CREATE INDEX seo_chapter_delivery_evidence_expiry_idx
    ON seo_chapter_delivery_evidence (verified_at, render_generation, chapter_id);
