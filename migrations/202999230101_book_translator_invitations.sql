-- S030: a pending offer is never an ACL or a financial assignment.
CREATE TABLE book_translator_invitations (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    book_id BIGINT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
    owner_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    recipient_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    ownership_revision BIGINT NOT NULL CHECK (ownership_revision > 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    decision TEXT CHECK (decision IN ('accepted','declined','cancelled')),
    CHECK (owner_id <> recipient_id)
);
CREATE UNIQUE INDEX book_translator_one_pending
    ON book_translator_invitations(book_id,recipient_id) WHERE decision IS NULL;
CREATE INDEX book_translator_inbox
    ON book_translator_invitations(recipient_id,id DESC) WHERE decision IS NULL;

-- Even a later transfer back to the same owner cannot revive old invitations.
CREATE FUNCTION cancel_old_book_translator_invitations()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE book_translator_invitations SET decision='cancelled'
    WHERE book_id=NEW.id AND decision IS NULL;
    RETURN NEW;
END;
$$;
CREATE TRIGGER book_translator_owner_change
    AFTER UPDATE OF owner_user_id ON books
    FOR EACH ROW WHEN (OLD.owner_user_id IS DISTINCT FROM NEW.owner_user_id)
    EXECUTE FUNCTION cancel_old_book_translator_invitations();
