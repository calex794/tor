//! B-owned cover-slot transition. G never updates book_cover_slots.
//! A single PG commit verifies actor, staged main/card pair and revision CAS.
use sqlx::{PgPool, Row};

mod private_preview;
pub use private_preview::{ModerationCurrentCover, PrivateBookCover};

#[derive(Clone)]
pub struct PgCoverSlots {
    pool: PgPool,
}
impl PgCoverSlots {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Read-only startup probe for the private moderation-candidate path.
    /// Require the database's independent approval fence before auto-start.
    pub async fn probe_worker_schema(&self) -> Result<(), sqlx::Error> {
        sqlx::query(
            "SELECT s.book_id,s.revision,r.book_id,r.job_id,r.submitted_by_user_id,
                    r.expected_slot_revision,r.state,r.superseded_at,
                    d.request_id,d.outcome
             FROM book_cover_slots s
             CROSS JOIN book_cover_review_requests r
             CROSS JOIN book_cover_review_decisions d LIMIT 0",
        )
        .execute(&self.pool)
        .await?;
        let guarded: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pg_catalog.pg_trigger
               WHERE tgrelid=to_regclass('public.book_cover_slots')
                 AND tgname='cover_slots_require_approval'
                 AND tgenabled IN ('O','A') AND NOT tgisinternal)",
        )
        .fetch_one(&self.pool)
        .await?;
        if !guarded {
            return Err(sqlx::Error::Protocol(
                "cover moderation approval guard unavailable".into(),
            ));
        }
        Ok(())
    }

    pub async fn current_slot(&self, book_id: i64) -> Result<Option<(i64, i64)>, sqlx::Error> {
        let row = sqlx::query("SELECT job_id,revision FROM book_cover_slots WHERE book_id=$1")
            .bind(book_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| Ok((row.try_get("job_id")?, row.try_get("revision")?)))
            .transpose()
    }

    /// Owner-facing status: worker completion is NOT moderation approval.
    /// The WHERE clause independently binds the Book's current owner and
    /// the latest job actor. No private object key or reviewer ID is returned.
    pub async fn owner_latest_status(
        &self,
        book_id: i64,
        owner_id: i64,
    ) -> Result<Option<String>, sqlx::Error> {
        if book_id <= 0 || owner_id <= 0 {
            return Ok(None);
        }
        sqlx::query_scalar(
            "SELECT CASE WHEN j.status='done' THEN
                 CASE
                   WHEN r.state='approved' AND s.is_withdrawn THEN 'moderation_withdrawn'
                   WHEN r.state='approved' THEN 'moderation_approved'
                   WHEN r.state='rejected' THEN 'moderation_rejected'
                   WHEN r.state='superseded' THEN 'moderation_superseded'
                   WHEN s.job_id IS NOT NULL AND r.id IS NULL THEN 'moderation_legacy'
                   ELSE 'moderation_pending'
                 END
               ELSE j.status END
             FROM cover_variant_jobs j
             JOIN books b ON b.id=j.book_id
             LEFT JOIN book_cover_review_requests r ON r.job_id=j.id
             LEFT JOIN book_cover_slots s ON s.book_id=j.book_id AND s.job_id=j.id
             WHERE j.book_id=$1 AND j.actor_user_id=$2 AND b.owner_user_id=$2
             ORDER BY j.id DESC LIMIT 1",
        )
        .bind(book_id)
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await
    }

    /// Worker-completed variants are staged for SITE moderation only.
    /// A G job no longer changes the public B cover slot.
    /// The legacy method name preserves the G worker interface; true means
    /// the candidate was queued, NOT that a cover was published.
    pub async fn attach_ready_job(
        &self,
        job_id: i64,
        lease_epoch: i64,
    ) -> Result<bool, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT j.book_id,j.expected_slot_revision,j.actor_user_id
             FROM cover_variant_jobs j
             JOIN books b ON b.id=j.book_id
             WHERE j.id=$1 AND j.lease_epoch=$2
               AND j.status IN ('running','ready') AND j.locked_until>now()
               AND b.owner_user_id=j.actor_user_id
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND b.visibility_status NOT IN ('blocked','hidden')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND (SELECT count(*) FROM cover_variants v WHERE v.job_id=j.id)=2
               AND EXISTS(SELECT 1 FROM cover_variants v
                   WHERE v.job_id=j.id AND v.variant_name='main')
               AND EXISTS(SELECT 1 FROM cover_variants v
                   WHERE v.job_id=j.id AND v.variant_name='card')
             FOR UPDATE OF b,j",
        )
        .bind(job_id)
        .bind(lease_epoch)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(job) = row else {
            return Ok(false);
        };
        let book_id: i64 = job.try_get("book_id")?;
        let expected: i64 = job.try_get("expected_slot_revision")?;
        let actor: i64 = job.try_get("actor_user_id")?;
        let current_revision: Option<i64> =
            sqlx::query_scalar("SELECT revision FROM book_cover_slots WHERE book_id=$1 FOR UPDATE")
                .bind(book_id)
                .fetch_optional(&mut *tx)
                .await?;
        if current_revision.unwrap_or(0) != expected {
            return Ok(false);
        }
        let existing: Option<String> =
            sqlx::query_scalar("SELECT state FROM book_cover_review_requests WHERE job_id=$1")
                .bind(job_id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(state) = existing {
            if state != "pending" {
                return Ok(false);
            }
            tx.commit().await?;
            return Ok(true);
        }
        sqlx::query(
            "UPDATE book_cover_review_requests
             SET state='superseded',superseded_at=clock_timestamp()
             WHERE book_id=$1 AND state='pending'",
        )
        .bind(book_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO book_cover_review_requests
             (book_id,job_id,submitted_by_user_id,expected_slot_revision)
             VALUES($1,$2,$3,$4)",
        )
        .bind(book_id)
        .bind(job_id)
        .bind(actor)
        .bind(expected)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum PublicCoverKind {
    Card,
    Main,
}

impl PublicCoverKind {
    pub fn from_route(value: &str) -> Option<Self> {
        match value {
            "card" => Some(Self::Card),
            "main" => Some(Self::Main),
            _ => None,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Main => "main",
        }
    }
}

/// Server-only internal read model: never render the private S3 key into HTML,
/// JSON or a redirect Location header. The HTTP layer must proxy and verify bytes.
#[derive(Clone, Eq, PartialEq)]
pub struct PublicCoverObject {
    pub storage_key: String,
    pub sha256: [u8; 32],
    pub size_bytes: i64,
    pub revision: i64,
}

impl PgCoverSlots {
    /// Reads only the currently attached, completed cover of a visible book.
    /// All visibility and current-owner checks happen in the SQL query.
    /// No cached result may bypass a subsequent unpublish/hold/delete operation.
    pub async fn public_variant(
        &self,
        book_id: i64,
        kind: PublicCoverKind,
    ) -> Result<Option<PublicCoverObject>, sqlx::Error> {
        if book_id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT v.storage_key,v.content_sha256,v.size_bytes,s.revision
             FROM books b
             JOIN book_cover_slots s ON s.book_id=b.id AND NOT s.is_withdrawn
             JOIN cover_variant_jobs j ON j.id=s.job_id AND j.book_id=b.id
             JOIN cover_variants v ON v.job_id=j.id AND v.variant_name=$2
             WHERE b.id=$1 AND b.visibility='public' AND b.visibility_status='active' AND b.lifecycle_status<>'pending_deletion' AND b.access_level='basic'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.owner_user_id=j.actor_user_id
               AND j.status='done'",
        )
        .bind(book_id)
        .bind(kind.as_str())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let storage_key: String = row.try_get("storage_key")?;
        let digest: Vec<u8> = row.try_get("content_sha256")?;
        let size_bytes: i64 = row.try_get("size_bytes")?;
        let revision: i64 = row.try_get("revision")?;
        let sha256: [u8; 32] = digest
            .try_into()
            .map_err(|_| sqlx::Error::Protocol("cover SHA-256 length mismatch".into()))?;
        if size_bytes <= 0
            || size_bytes > 8 * 1024 * 1024
            || revision <= 0
            || !storage_key.starts_with("staging/covers/variants/")
            || storage_key.len() > 512
            || storage_key.contains("..")
            || storage_key.contains("//")
            || !storage_key.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_')
            })
        {
            return Err(sqlx::Error::Protocol(
                "invalid stored public cover variant metadata".into(),
            ));
        }
        Ok(Some(PublicCoverObject {
            storage_key,
            sha256,
            size_bytes,
            revision,
        }))
    }
}

impl PgCoverSlots {
    /// A bounded single-query projection for H/F cards, with exactly the same
    /// fail-closed visibility, ownership and attached-variant predicates as
    /// public_variant. A client-supplied id list can never reveal an S3 key.
    pub async fn public_card_ids(
        &self,
        ids: &[u64],
    ) -> Result<std::collections::HashSet<u64>, sqlx::Error> {
        if ids.is_empty() {
            return Ok(std::collections::HashSet::new());
        }
        if ids.len() > 100 {
            return Err(sqlx::Error::Protocol(
                "cover projection batch too large".into(),
            ));
        }
        let ids = ids
            .iter()
            .map(|id| {
                i64::try_from(*id).map_err(|_| sqlx::Error::Protocol("invalid book id".into()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let rows: Vec<i64> = sqlx::query_scalar(
            "SELECT b.id FROM books b
             JOIN book_cover_slots s ON s.book_id=b.id AND NOT s.is_withdrawn
             JOIN cover_variant_jobs j ON j.id=s.job_id AND j.book_id=b.id
             JOIN cover_variants v ON v.job_id=j.id AND v.variant_name='card'
             WHERE b.id=ANY($1::bigint[])
               AND b.visibility='public' AND b.visibility_status='active' AND b.lifecycle_status<>'pending_deletion' AND b.access_level='basic' AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.owner_user_id=j.actor_user_id AND j.status='done'",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|id| {
                u64::try_from(id)
                    .map_err(|_| sqlx::Error::Protocol("invalid stored book id".into()))
            })
            .collect()
    }
}

#[cfg(test)]
mod public_cover_tests {
    use super::PublicCoverKind;

    #[test]
    fn accepts_only_bounded_cover_variants() {
        const CARD: &str = PublicCoverKind::Card.as_str();
        const MAIN: &str = PublicCoverKind::Main.as_str();
        assert_eq!((CARD, MAIN), ("card", "main"));
        assert!(PublicCoverKind::from_route("card").is_some());
        assert!(PublicCoverKind::from_route("main").is_some());
        for invalid in ["", "CARD", "../card", "source", "thumb", "card/../main"] {
            assert!(PublicCoverKind::from_route(invalid).is_none());
        }
    }
}
