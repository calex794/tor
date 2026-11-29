-- S3-ADMIN-02b1: immutable encrypted candidate history, not activation.
CREATE TABLE admin_s3_profile_generations (
    nonce BYTEA PRIMARY KEY CHECK (octet_length(nonce)=12),
    bucket TEXT NOT NULL CHECK (octet_length(bucket) BETWEEN 3 AND 63),
    ciphertext BYTEA NOT NULL CHECK (octet_length(ciphertext) BETWEEN 42 AND 402),
    verified_at TIMESTAMPTZ NOT NULL,
    updated_by_user_id BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT
);

-- Only the current structurally valid V2 candidate can be backfilled.
-- V1 and invalid envelopes remain inert metadata. The loader still authenticates V2.
INSERT INTO admin_s3_profile_generations
    (nonce,bucket,ciphertext,verified_at,updated_by_user_id)
SELECT nonce,bucket,ciphertext,verified_at,updated_by_user_id
FROM admin_s3_profiles
WHERE encryption_version=2 AND NOT active
  AND octet_length(bucket) BETWEEN 3 AND 63
  AND octet_length(ciphertext) BETWEEN 42 AND 402;

CREATE FUNCTION admin_s3_protect_generation()
RETURNS TRIGGER LANGUAGE plpgsql SET search_path=pg_catalog,pg_temp AS $$
BEGIN
    RAISE EXCEPTION 'S3 candidate generation is immutable' USING ERRCODE='23514';
END;
$$;

CREATE TRIGGER admin_s3_generation_immutable
BEFORE UPDATE OR DELETE OR TRUNCATE ON admin_s3_profile_generations
FOR EACH STATEMENT EXECUTE FUNCTION admin_s3_protect_generation();

COMMENT ON TABLE admin_s3_profile_generations IS
    'Encrypted V2 candidate generations only; nonce identity, no activation or runtime credential fallback.';
