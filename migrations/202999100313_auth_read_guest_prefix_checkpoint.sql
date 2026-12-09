-- AUTH-READ-02c3b4: one rebuildable catalog cursor, independent of reading rights.
-- Workers use a short epoch-fenced lease; the cursor never stores source text.
CREATE TABLE guest_prefix_sweep_checkpoint (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    book_id BIGINT NOT NULL DEFAULT 0 CHECK (book_id>=0),
    policy_revision BIGINT NOT NULL DEFAULT 0 CHECK (policy_revision>=0),
    after_chapter_no INTEGER NOT NULL DEFAULT 0 CHECK (after_chapter_no>=0),
    lease_epoch BIGINT NOT NULL DEFAULT 0 CHECK (lease_epoch>=0),
    lease_until TIMESTAMPTZ,
    next_step_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    CHECK ((policy_revision=0 AND after_chapter_no=0)
        OR (policy_revision>0 AND book_id>0))
);
INSERT INTO guest_prefix_sweep_checkpoint(singleton) VALUES(TRUE);
