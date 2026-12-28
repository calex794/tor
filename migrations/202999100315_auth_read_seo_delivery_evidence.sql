-- AUTH-READ-04c2a: rebuildable SEO delivery evidence, not reader entitlement.
-- No activation, source text, capability, object key or retention reference.
-- A trusted renderer generation is assigned by the later publication barrier.
-- No FK to chapters/editions: derived entries must not obstruct authorized GC.
-- Reads always intersect the live publication and anonymous access facts.
CREATE TABLE seo_chapter_delivery_evidence (
    render_generation BIGINT NOT NULL CHECK (render_generation>0),
    chapter_id BIGINT NOT NULL CHECK (chapter_id>0),
    book_id BIGINT NOT NULL CHECK (book_id>0),
    version_id BIGINT NOT NULL CHECK (version_id>0),
    policy_revision BIGINT NOT NULL CHECK (policy_revision>=0),
    fact_sha256 BYTEA NOT NULL CHECK (octet_length(fact_sha256)=32),
    body_sha256 BYTEA NOT NULL CHECK (octet_length(body_sha256)=32),
    body_bytes INTEGER NOT NULL CHECK (body_bytes BETWEEN 1 AND 200000),
    verified_at TIMESTAMPTZ NOT NULL DEFAULT statement_timestamp(),
    PRIMARY KEY (render_generation,chapter_id)
);
