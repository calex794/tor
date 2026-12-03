-- MAIL-AUTH-04a: a separate explicit confirmation request; no queue or send permit.
-- IDs are non-reused and cannot alias the initial event (event_id=user_id).
CREATE SEQUENCE account_registration_resend_event_seq AS BIGINT NO CYCLE;
CREATE TABLE account_registration_resend_requests (
    id BIGINT PRIMARY KEY CHECK (id>0),
    user_id BIGINT NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    mailbox_revision BIGINT NOT NULL CHECK (mailbox_revision>0),
    address_sha256 BYTEA NOT NULL CHECK (octet_length(address_sha256)=32),
    recipient_key BYTEA NOT NULL CHECK (octet_length(recipient_key)=32),
    registration_ip_key BYTEA CHECK (octet_length(registration_ip_key)=32),
    key_binding BYTEA NOT NULL CHECK (octet_length(key_binding)=32),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    forwarded_at TIMESTAMPTZ,
    CHECK (id<>user_id),
    CHECK (forwarded_at IS NULL OR forwarded_at>=created_at)
);
ALTER SEQUENCE account_registration_resend_event_seq
    OWNED BY account_registration_resend_requests.id;
CREATE INDEX account_registration_resend_pending
    ON account_registration_resend_requests(id) WHERE forwarded_at IS NULL;
CREATE INDEX account_registration_resend_expiry
    ON account_registration_resend_requests(created_at,id);

-- Match the existing account-first mailbox invalidation order.
CREATE FUNCTION invalidate_account_registration_resend() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM account_registration_resend_requests WHERE user_id=NEW.id;
    RETURN NEW;
END;
$$;
CREATE TRIGGER account_registration_resend_invalidation
    AFTER UPDATE OF email_normalized,account_state ON users
    FOR EACH ROW
    WHEN (OLD.email_normalized IS DISTINCT FROM NEW.email_normalized
          OR OLD.account_state IS DISTINCT FROM NEW.account_state)
    EXECUTE FUNCTION invalidate_account_registration_resend();
