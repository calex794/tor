-- S3-ADMIN-02b2: stopped, reviewed generation selection. Not live activation.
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
            'storage.s3.generation.select.v1'
        )
        AND step_up_resource_id>0 AND step_up_revision>0
        AND octet_length(step_up_payload_digest)=32
        AND step_up_issued_at IS NOT NULL
        AND step_up_expires_at>step_up_issued_at
        AND step_up_expires_at<=step_up_issued_at+INTERVAL '5 minutes'
        AND (step_up_used_at IS NULL OR step_up_used_at>=step_up_issued_at)
    )
);


ALTER TABLE admin_s3_profile_generations
    ADD CONSTRAINT admin_s3_generation_bucket_nonce UNIQUE (bucket,nonce);

-- One append-only receipt is both the review decision and its audit.
-- Empty history means revision 1 and no selected or previous generation.
CREATE TABLE admin_s3_generation_selections (
    revision BIGINT PRIMARY KEY CHECK (revision>1),
    bucket TEXT NOT NULL,
    selected_nonce BYTEA NOT NULL,
    previous_nonce BYTEA,
    actor_user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK (action IN ('select','rollback')),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (bucket,selected_nonce)
        REFERENCES admin_s3_profile_generations(bucket,nonce) ON DELETE RESTRICT,
    FOREIGN KEY (bucket,previous_nonce)
        REFERENCES admin_s3_profile_generations(bucket,nonce) ON DELETE RESTRICT,
    CHECK (previous_nonce IS NULL OR selected_nonce<>previous_nonce),
    CHECK ((revision=2 AND previous_nonce IS NULL AND action='select')
        OR (revision>2 AND previous_nonce IS NOT NULL))
);
CREATE TRIGGER admin_s3_selection_immutable
BEFORE UPDATE OR DELETE OR TRUNCATE ON admin_s3_generation_selections
FOR EACH STATEMENT EXECUTE FUNCTION admin_s3_protect_generation();

COMMENT ON TABLE admin_s3_generation_selections IS
    'Stopped review decisions only, never provider approval or runtime activation; latest revision identifies desired and previous encrypted generations.';
