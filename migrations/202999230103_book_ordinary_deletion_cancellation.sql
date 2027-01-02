-- STATE-02 / #2172: an owner withdrawal is not a moderator decision.
-- Preserve the request and its frozen archive; one immutable withdrawal per revision.
CREATE TABLE book_ordinary_deletion_cancellations (
    book_id BIGINT NOT NULL,
    request_revision BIGINT NOT NULL,
    owner_user_id BIGINT NOT NULL CHECK (owner_user_id > 0),
    next_revision BIGINT NOT NULL CHECK (next_revision = request_revision + 1),
    cancelled_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (book_id, request_revision),
    CONSTRAINT book_ordinary_deletion_cancellations_request_fk
        FOREIGN KEY (book_id, request_revision)
        REFERENCES book_ordinary_deletion_requests(book_id, request_revision)
        ON DELETE RESTRICT
);

CREATE TRIGGER book_ordinary_deletion_cancellations_immutable
    BEFORE UPDATE OR DELETE ON book_ordinary_deletion_cancellations
    FOR EACH ROW EXECUTE FUNCTION book_ordinary_deletion_review_immutable();
