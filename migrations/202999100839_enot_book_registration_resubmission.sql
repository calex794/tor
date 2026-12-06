-- ENOT-04: owner retry is a new pending request, never approval or public activation.
ALTER TABLE books
    ADD COLUMN registration_submission_revision BIGINT NOT NULL DEFAULT 0
        CHECK (registration_submission_revision >= 0),
    ADD COLUMN registration_resubmitted_at TIMESTAMPTZ,
    ADD CONSTRAINT books_registration_resubmission_identity CHECK (
        (registration_submission_revision=0)=(registration_resubmitted_at IS NULL)
    );

CREATE TABLE book_registration_resubmissions (
    book_id BIGINT NOT NULL REFERENCES books(id) ON DELETE RESTRICT,
    submission_revision BIGINT NOT NULL CHECK (submission_revision > 0),
    author_user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    previous_rejection_id BIGINT NOT NULL REFERENCES book_registration_decisions(id) ON DELETE RESTRICT,
    previous_visibility_revision BIGINT NOT NULL CHECK (previous_visibility_revision > 0),
    pending_visibility_revision BIGINT NOT NULL
        CHECK (pending_visibility_revision=previous_visibility_revision+1),
    submitted_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (book_id,submission_revision),
    UNIQUE (book_id,previous_rejection_id)
);
CREATE TRIGGER book_registration_resubmissions_append_only
    BEFORE UPDATE OR DELETE ON book_registration_resubmissions
    FOR EACH ROW EXECUTE FUNCTION registration_decision_immutable();
