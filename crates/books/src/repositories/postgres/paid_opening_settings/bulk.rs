//! Owner-scoped, bounded settings preview. No slot or execution-cap writes.
use super::*;
use std::collections::HashSet;

pub const MAX_OWNER_OPENING_BATCH: usize = 100;

#[derive(Debug)]
pub struct OwnedOpeningRow {
    pub id: i64,
    pub title: String,
    pub ownership_revision: i64,
    pub revision: i64,
    pub selection: PaidOpeningWrite,
}

#[derive(Debug)]
pub struct OwnedOpeningBatch {
    pub books: Vec<OwnedOpeningRow>,
    pub author: Option<(i64, PaidOpeningCadence)>,
}

impl PgAuthoring {
    pub async fn preview_owned_paid_opening_batch(
        &self,
        actor: i64,
        digest: &[u8; 32],
        ids: &[i64],
    ) -> Result<OwnedOpeningBatch, AuthorError> {
        if actor <= 0
            || ids.is_empty()
            || ids.len() > MAX_OWNER_OPENING_BATCH
            || ids.iter().any(|id| *id <= 0)
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query(
            "SELECT set_config('statement_timeout','2s',true),
                    set_config('lock_timeout','100ms',true),
                    set_config('transaction_timeout','2500ms',true)",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        let rows = sqlx::query(
            "SELECT b.id,b.title,ownership.epoch,COALESCE(p.revision,0) AS revision,
                    CASE WHEN p.owner_user_id=$1 AND p.ownership_revision=ownership.epoch
                         THEN p.mode ELSE 'off' END AS mode,
                    p.cadence_enabled AS enabled,p.chapters_per_slot,
                    p.interval_days,p.moscow_minute,p.configured_cap
             FROM unnest($2::BIGINT[]) WITH ORDINALITY AS wanted(id,ord)
             JOIN books b ON b.id=wanted.id
             CROSS JOIN LATERAL (
                 SELECT COALESCE(MAX(id)+1,1) AS epoch
                 FROM book_owner_transfer_events WHERE book_id=b.id
             ) ownership
             LEFT JOIN book_paid_opening_settings p ON p.book_id=b.id
             WHERE b.owner_user_id=$1 AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                   AND m.user_id=$1 AND m.is_active AND m.role='owner')
             ORDER BY wanted.ord",
        )
        .bind(actor)
        .bind(ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let mut books = Vec::with_capacity(rows.len());
        for row in rows {
            let selection = match row.try_get("mode").map_err(|_| AuthorError::Unavailable)? {
                "off" => PaidOpeningWrite::Off,
                "inherit" => PaidOpeningWrite::Inherit,
                "override" => PaidOpeningWrite::Override(PaidOpeningCadence::from_row(&row)?),
                _ => return Err(AuthorError::Unavailable),
            };
            selection.validate().map_err(|_| AuthorError::Unavailable)?;
            books.push(OwnedOpeningRow {
                id: row.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                ownership_revision: row.try_get("epoch").map_err(|_| AuthorError::Unavailable)?,
                revision: row
                    .try_get("revision")
                    .map_err(|_| AuthorError::Unavailable)?,
                selection,
            });
        }
        let author = sqlx::query(
            "SELECT revision,enabled,chapters_per_slot,interval_days,moscow_minute,configured_cap
             FROM author_paid_opening_defaults WHERE user_id=$1 FOR SHARE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .map(|row| {
            let cadence = PaidOpeningCadence::from_row(&row)?;
            cadence
                .configuration()
                .map_err(|_| AuthorError::Unavailable)?;
            Ok::<_, AuthorError>((
                row.try_get("revision")
                    .map_err(|_| AuthorError::Unavailable)?,
                cadence,
            ))
        })
        .transpose()?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(OwnedOpeningBatch { books, author })
    }
}
