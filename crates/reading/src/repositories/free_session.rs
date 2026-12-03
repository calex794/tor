//! Serialize a live session check with a FREE reader mutation.
use sqlx::{Postgres, Transaction};

pub(super) async fn lock_actor_session(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    digest: Option<&[u8; 32]>,
) -> Result<bool, sqlx::Error> {
    let Some(digest) = digest else {
        // Only the old trusted open-policy port may omit a session. Its
        // edition query independently rejects restricted guest extent.
        return Ok(true);
    };
    let allowed: Option<i64> = sqlx::query_scalar(
        "SELECT user_id FROM sessions
         WHERE user_id=$1 AND token_hash=$2 AND revoked_at IS NULL
           AND expires_at>clock_timestamp() FOR SHARE",
    )
    .bind(actor)
    .bind(digest.as_slice())
    .fetch_optional(&mut **tx)
    .await?;
    Ok(allowed.is_some())
}
