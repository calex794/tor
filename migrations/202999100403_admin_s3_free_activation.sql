-- S3-ADMIN-03b3b: durable FREE activation authorization, no runtime switch.
ALTER TABLE sessions DROP CONSTRAINT sessions_step_up_proof_shape;
ALTER TABLE sessions ADD CONSTRAINT sessions_step_up_proof_shape CHECK (
    (
        step_up_proof_hash IS NULL AND step_up_scope IS NULL
        AND step_up_resource_id IS NULL AND step_up_revision IS NULL
        AND step_up_payload_digest IS NULL AND step_up_issued_at IS NULL
        AND step_up_expires_at IS NULL AND step_up_used_at IS NULL
    ) OR (
        step_up_proof_hash IS NOT NULL AND octet_length(step_up_proof_hash)=32
        AND step_up_scope IN (
            'finance.refund.approve.v1',
            'book.owner.transfer.v1',
            'book.revenue.shares.v1',
            'finance.payout.post.v1',
            'storage.s3.connection.save.v1',
            'mail.postbox.profile.save.v1',
            'mail.launch.activate.v1',
            'storage.s3.generation.select.v1',
            'storage.s3.free.activate.v1'
        )
        AND step_up_resource_id>0 AND step_up_revision>0
        AND octet_length(step_up_payload_digest)=32
        AND step_up_issued_at IS NOT NULL
        AND step_up_expires_at>step_up_issued_at
        AND step_up_expires_at<=step_up_issued_at+INTERVAL '5 minutes'
        AND (step_up_used_at IS NULL OR step_up_used_at>=step_up_issued_at)
    )
);

ALTER TABLE admin_s3_generation_selections
    ADD CONSTRAINT admin_s3_review_exact_identity
    UNIQUE (revision,bucket,selected_nonce);

-- An independently reviewed operator attestation, not a provider probe.
-- The application can read but cannot mint or alter these records, including
-- after a broad DML grant is reapplied on a restored database.
CREATE TABLE admin_s3_free_activation_approvals (
    approval_id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    review_revision BIGINT NOT NULL CHECK (review_revision>1),
    bucket TEXT NOT NULL,
    selected_nonce BYTEA NOT NULL,
    provider_sha256 BYTEA NOT NULL CHECK (
        octet_length(provider_sha256)=32
        AND provider_sha256<>decode(repeat('00',32),'hex')),
    recovery_sha256 BYTEA NOT NULL CHECK (
        octet_length(recovery_sha256)=32
        AND recovery_sha256<>decode(repeat('00',32),'hex')),
    approved_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    UNIQUE (approval_id,review_revision,bucket,selected_nonce),
    FOREIGN KEY (review_revision,bucket,selected_nonce)
        REFERENCES admin_s3_generation_selections(revision,bucket,selected_nonce)
        ON DELETE RESTRICT,
    CHECK (expires_at=approved_at+INTERVAL '15 minutes')
);

CREATE FUNCTION admin_s3_admit_free_approval()
RETURNS TRIGGER LANGUAGE plpgsql SET search_path=pg_catalog,pg_temp AS $$
BEGIN
    IF current_user<>'tor_migrator' THEN
        RAISE EXCEPTION 'S3 activation approval requires migration owner'
            USING ERRCODE='42501';
    END IF;
    NEW.approved_at := clock_timestamp();
    NEW.expires_at := NEW.approved_at+INTERVAL '15 minutes';
    RETURN NEW;
END;
$$;

CREATE TRIGGER admin_s3_free_approval_owner
BEFORE INSERT ON admin_s3_free_activation_approvals
FOR EACH ROW EXECUTE FUNCTION admin_s3_admit_free_approval();
CREATE TRIGGER admin_s3_free_approval_immutable
BEFORE UPDATE OR DELETE OR TRUNCATE ON admin_s3_free_activation_approvals
FOR EACH STATEMENT EXECUTE FUNCTION admin_s3_protect_generation();

REVOKE INSERT,UPDATE,DELETE,TRUNCATE ON admin_s3_free_activation_approvals FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname='tor_app') THEN
        REVOKE INSERT,UPDATE,DELETE,TRUNCATE ON admin_s3_free_activation_approvals FROM tor_app;
        GRANT SELECT ON admin_s3_free_activation_approvals TO tor_app;
    END IF;
END;
$$;

-- An immutable authorization receipt is independent of later reviews/saves.
-- The latest activation revision is recovered as metadata; the process still
-- needs its own validated activation gate before exposing a client.
CREATE TABLE admin_s3_free_activations (
    activation_revision BIGINT PRIMARY KEY CHECK (activation_revision>1),
    previous_activation_revision BIGINT REFERENCES admin_s3_free_activations(activation_revision)
        ON DELETE RESTRICT,
    review_revision BIGINT NOT NULL UNIQUE CHECK (review_revision>1),
    bucket TEXT NOT NULL,
    selected_nonce BYTEA NOT NULL,
    approval_id BIGINT NOT NULL UNIQUE,
    actor_user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    intent_digest BYTEA NOT NULL UNIQUE CHECK (octet_length(intent_digest)=32),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (approval_id,review_revision,bucket,selected_nonce)
        REFERENCES admin_s3_free_activation_approvals(
            approval_id,review_revision,bucket,selected_nonce) ON DELETE RESTRICT,
    CHECK ((activation_revision=2 AND previous_activation_revision IS NULL)
        OR (activation_revision>2 AND previous_activation_revision IS NOT NULL
            AND previous_activation_revision=activation_revision-1))
);

CREATE TRIGGER admin_s3_free_activation_immutable
BEFORE UPDATE OR DELETE OR TRUNCATE ON admin_s3_free_activations
FOR EACH STATEMENT EXECUTE FUNCTION admin_s3_protect_generation();

COMMENT ON TABLE admin_s3_free_activation_approvals IS
    'Migration-owner attestation of separately verified provider and DR reports; no application admission endpoint.';
COMMENT ON TABLE admin_s3_free_activations IS
    'Durable exact-intent authorization receipts; no automatic runtime activation, bucket migration or credential revocation.';
