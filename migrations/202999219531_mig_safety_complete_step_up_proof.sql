-- MIG-SAFETY-03: a present session proof must have complete binding fields.
-- SQL CHECK accepts UNKNOWN, so the existing comparisons alone do not reject
-- NULL scope/resource/revision/payload/expiry. Preserve all existing scope,
-- range, hash, expiry and empty-proof checks; consumed proofs remain valid rows.
-- A malformed retained row blocks the upgrade; never invent proof material.
ALTER TABLE public.sessions
    ADD CONSTRAINT mig_safety_step_up_complete CHECK (
        step_up_proof_hash IS NULL OR (
            step_up_scope IS NOT NULL
            AND step_up_resource_id IS NOT NULL
            AND step_up_revision IS NOT NULL
            AND step_up_payload_digest IS NOT NULL
            AND step_up_expires_at IS NOT NULL
        )
    );
