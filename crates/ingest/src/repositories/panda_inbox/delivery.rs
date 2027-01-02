//! Fence the service credential again in every database transaction.
use super::{database_error, PgPandaInbox};
use crate::domain::{
    panda_delivery::{Lease, Receipt},
    panda_inbox::{InboxError, Scope},
};

impl PgPandaInbox {
    pub async fn claim_delivery(
        &self,
        digest: &[u8; 32],
        scope: Scope,
    ) -> Result<Option<Lease>, InboxError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        Self::fenced_principal(&mut tx, digest, scope).await?;
        sqlx::query("SELECT public.panda_reap_delivery($1)")
            .bind(scope.bot_id)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
        let row: Option<(i64, i64, i64)> = sqlx::query_as(
            "SELECT intent,epoch,binding_revision FROM public.panda_claim_admin_test_delivery($1,$2,$3)",
        )
        .bind(scope.bot_id)
        .bind(scope.profile)
        .bind(scope.stage)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(row.map(|(intent, epoch, binding_revision)| Lease {
            intent,
            epoch,
            binding_revision,
        }))
    }

    pub async fn begin_delivery(
        &self,
        digest: &[u8; 32],
        scope: Scope,
        lease: Lease,
    ) -> Result<(i64, i64), InboxError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        Self::fenced_principal(&mut tx, digest, scope).await?;
        let row: Option<(i64, i64)> = sqlx::query_as(
            "SELECT attempt,destination FROM public.panda_begin_admin_test_delivery($1,$2,$3,$4,$5,$6)",
        )
        .bind(scope.bot_id)
        .bind(scope.profile)
        .bind(scope.stage)
        .bind(lease.intent)
        .bind(lease.epoch)
        .bind(lease.binding_revision)
        .fetch_optional(&mut *tx)
        .await
        .map_err(database_error)?;
        let grant = row.ok_or(InboxError::Conflict)?;
        tx.commit().await.map_err(database_error)?;
        Ok(grant)
    }

    pub async fn record_delivery(
        &self,
        digest: &[u8; 32],
        scope: Scope,
        lease: Lease,
        attempt: i64,
        receipt: Receipt,
        moved_tag: Option<[u8; 32]>,
    ) -> Result<(), InboxError> {
        let mut tx = self.pool.begin().await.map_err(database_error)?;
        Self::fenced_principal(&mut tx, digest, scope).await?;
        let (kind, message, retry) = receipt.fields();
        let recorded: bool = sqlx::query_scalar(
            "SELECT public.panda_record_admin_test_delivery($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
        )
        .bind(scope.bot_id)
        .bind(scope.profile)
        .bind(scope.stage)
        .bind(lease.intent)
        .bind(lease.epoch)
        .bind(lease.binding_revision)
        .bind(attempt)
        .bind(kind)
        .bind(message)
        .bind(retry)
        .bind(moved_tag.as_ref().map(|tag| tag.as_slice()))
        .fetch_one(&mut *tx)
        .await
        .map_err(database_error)?;
        if !recorded {
            return Err(InboxError::Conflict);
        }
        tx.commit().await.map_err(database_error)?;
        Ok(())
    }
}
