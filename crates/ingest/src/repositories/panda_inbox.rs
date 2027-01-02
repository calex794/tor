//! CORE-002/008. Reuse the fenced SQL transactions from TOR #2184.
use crate::domain::panda_inbox::{Cursor, InboxError, Scope};
use sqlx::{PgPool, Postgres, Transaction};

mod admin_link;
mod consumer;
mod delivery;

#[derive(Clone)]
pub struct PgPandaInbox {
    pool: PgPool,
}

const PRINCIPAL: &str = "SELECT s.bot_id,s.profile,s.stage
    FROM public.panda_service_principals p
    JOIN public.panda_poll_streams s ON s.bot_id=p.bot_id
    WHERE p.enabled AND p.credential_sha256=$1";

impl PgPandaInbox {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn authenticate(&self, digest: &[u8; 32]) -> Result<Scope, InboxError> {
        let row: Option<(i64, String, String)> = sqlx::query_as(PRINCIPAL)
            .bind(digest.as_slice())
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| InboxError::Unavailable)?;
        scope(row)
    }

    async fn fenced_principal(
        tx: &mut Transaction<'_, Postgres>,
        digest: &[u8; 32],
        expected: Scope,
    ) -> Result<(), InboxError> {
        // Recheck the key and scope under a row lock. Rotation/revocation
        // serializes with the state change, not only the initial HTTP check.
        let row: Option<(i64, String, String)> = sqlx::query_as(
            "SELECT s.bot_id,s.profile,s.stage
             FROM public.panda_service_principals p
             JOIN public.panda_poll_streams s ON s.bot_id=p.bot_id
             WHERE p.enabled AND p.credential_sha256=$1 FOR SHARE OF p",
        )
        .bind(digest.as_slice())
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| InboxError::Unavailable)?;
        if scope(row)? != expected {
            return Err(InboxError::Unauthorized);
        }
        Ok(())
    }

    pub async fn claim(&self, digest: &[u8; 32], expected: Scope) -> Result<Cursor, InboxError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| InboxError::Unavailable)?;
        Self::fenced_principal(&mut tx, digest, expected).await?;
        let row: Option<(i64, i64)> =
            sqlx::query_as("SELECT epoch,poll_offset FROM public.panda_claim_poll($1,$2,$3)")
                .bind(expected.bot_id)
                .bind(expected.profile)
                .bind(expected.stage)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database_error)?;
        let (generation, offset) = row.ok_or(InboxError::Conflict)?;
        tx.commit().await.map_err(|_| InboxError::Unavailable)?;
        Ok(Cursor {
            scope: expected,
            generation,
            offset,
        })
    }

    pub async fn commit(
        &self,
        digest: &[u8; 32],
        cursor: Cursor,
        ids: &[i64],
        envelopes: &[Vec<u8>],
    ) -> Result<Cursor, InboxError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| InboxError::Unavailable)?;
        Self::fenced_principal(&mut tx, digest, cursor.scope).await?;
        let next: Option<i64> =
            sqlx::query_scalar("SELECT public.panda_commit_poll($1,$2,$3,$4,$5,$6,$7)")
                .bind(cursor.scope.bot_id)
                .bind(cursor.scope.profile)
                .bind(cursor.scope.stage)
                .bind(cursor.generation)
                .bind(cursor.offset)
                .bind(ids)
                .bind(envelopes)
                .fetch_one(&mut *tx)
                .await
                .map_err(database_error)?;
        let offset = next.ok_or(InboxError::Conflict)?;
        tx.commit().await.map_err(|_| InboxError::Unavailable)?;
        Ok(Cursor { offset, ..cursor })
    }
}

fn scope(row: Option<(i64, String, String)>) -> Result<Scope, InboxError> {
    let (bot_id, profile, stage) = row.ok_or(InboxError::Unauthorized)?;
    Scope::new(bot_id, &profile, &stage).map_err(|_| InboxError::Unavailable)
}

fn database_error(error: sqlx::Error) -> InboxError {
    match error
        .as_database_error()
        .and_then(|db| db.code())
        .as_deref()
    {
        Some("22023") => InboxError::Invalid,
        Some("23505") => InboxError::Conflict,
        _ => InboxError::Unavailable,
    }
}
