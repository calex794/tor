//! Shared exact-intent proof consumption for S3 saves and stopped selection.
use super::AdminS3Error;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};

pub(super) async fn consume(
    tx: &mut Transaction<'_, Postgres>,
    digest: &[u8; 32],
    proof_token: &str,
    scope: &str,
    revision: i64,
    intent: &[u8; 32],
) -> Result<i64, AdminS3Error> {
    if proof_token.len() != 43
        || !proof_token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(AdminS3Error::StepUpRequired);
    }
    let proof_hash = Sha256::digest(proof_token.as_bytes());
    let actor: Option<i64> = sqlx::query_scalar(
        "SELECT u.id FROM users u
         JOIN sessions s ON s.user_id=u.id
         JOIN account_roles r ON r.user_id=u.id
            AND r.role='administrator' AND r.is_active
         WHERE s.token_hash=$1 AND s.revoked_at IS NULL
            AND s.expires_at>clock_timestamp() AND u.account_state='active'
         FOR SHARE OF u,r",
    )
    .bind(digest.as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AdminS3Error::Unavailable)?;
    let Some(actor) = actor else {
        return Err(AdminS3Error::Forbidden);
    };
    // This conditional update locks the session and rechecks its current
    // lifetime after the role/account locks. The proof is consumed only if
    // the enclosing transaction commits, and cannot be replayed.
    let consumed = sqlx::query(
        "UPDATE sessions SET step_up_used_at=clock_timestamp()
         WHERE user_id=$1 AND token_hash=$2 AND revoked_at IS NULL
           AND expires_at>clock_timestamp()
           AND step_up_proof_hash=$3 AND step_up_scope=$4
           AND step_up_resource_id=1 AND step_up_revision=$6
           AND step_up_payload_digest=$5
           AND step_up_issued_at<=clock_timestamp()
           AND step_up_expires_at>clock_timestamp() AND step_up_used_at IS NULL",
    )
    .bind(actor)
    .bind(digest.as_slice())
    .bind(proof_hash.as_slice())
    .bind(scope)
    .bind(intent.as_slice())
    .bind(revision)
    .execute(&mut **tx)
    .await
    .map_err(|_| AdminS3Error::Unavailable)?
    .rows_affected();
    if consumed != 1 {
        return Err(AdminS3Error::StepUpRequired);
    }
    Ok(actor)
}
