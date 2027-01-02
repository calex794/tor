//! Bounded administrator-only metadata projection for existing moderation queues.
//! This is not a new queue, a decision authority, or a public identity lookup.
use super::{
    moderation_books::{current_site_reviewer, ModerationBooksError},
    PgAccounts,
};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub enum ModerationCardKind {
    Registration,
    Cover,
    Deletion,
}

#[derive(Debug)]
pub struct ModerationCardInfo {
    pub actor_id: Option<i64>,
    pub actor_exists: bool,
    pub actor_label: Option<String>,
    pub access_level: Option<String>,
    pub waiting_seconds: i64,
    pub approved_cover_revision: Option<i64>,
}

pub type ModerationCardInfos = HashMap<(i64, i64), ModerationCardInfo>;

const MAX_CARDS: usize = 40;

macro_rules! projection {
    ($source:literal) => {
        concat!(
            "WITH keys(id, revision) AS (
                SELECT * FROM unnest($1::bigint[], $2::bigint[])
            ), pending AS (",
            $source,
            ")
            SELECT p.id,p.revision,p.actor_id,u.id IS NOT NULL,
                   CASE WHEN s.handle IS NOT NULL THEN '@'||s.handle
                        WHEN strpos(lower(u.display_name),u.email_normalized)=0
                        THEN u.display_name END,
                   p.access_level,
                   GREATEST(0, floor(extract(epoch FROM now()-p.submitted_at)))::bigint,
                   CASE WHEN v.job_id IS NOT NULL THEN c.revision END
            FROM pending p
            LEFT JOIN users u ON u.id=p.actor_id
            LEFT JOIN account_settings s ON s.user_id=u.id
            LEFT JOIN book_cover_slots c ON c.book_id=p.cover_book_id
                AND NOT c.is_withdrawn AND c.revision>0
                AND (p.expected_cover_revision IS NULL OR c.revision=p.expected_cover_revision)
                AND c.job_id IS DISTINCT FROM p.candidate_job_id
            LEFT JOIN cover_variant_jobs j ON j.id=c.job_id AND j.book_id=p.cover_book_id
                AND j.actor_user_id=p.book_owner_id AND j.status='done'
            LEFT JOIN cover_variants v ON v.job_id=j.id AND v.variant_name='card'"
        )
    };
}

const REGISTRATION: &str = projection!(
    "SELECT b.id,b.visibility_status_revision AS revision,b.owner_user_id AS actor_id,
            b.access_level,COALESCE(b.registration_resubmitted_at,b.created_at) AS submitted_at,
            NULL::bigint AS cover_book_id,NULL::bigint AS expected_cover_revision,
            NULL::bigint AS candidate_job_id,b.owner_user_id AS book_owner_id
     FROM keys k JOIN books b ON b.id=k.id AND b.visibility_status_revision=k.revision
     WHERE b.registration_requires_review AND b.visibility_status='pending_moderation'
       AND b.registration_approval_decision_id IS NULL AND NOT b.is_deleted"
);

const COVER: &str = projection!(
    "SELECT r.id,r.expected_slot_revision AS revision,r.submitted_by_user_id AS actor_id,
            b.access_level,r.submitted_at,b.id AS cover_book_id,
            r.expected_slot_revision AS expected_cover_revision,r.job_id AS candidate_job_id,
            b.owner_user_id AS book_owner_id
     FROM keys k JOIN book_cover_review_requests r
       ON r.id=k.id AND r.expected_slot_revision=k.revision
     JOIN books b ON b.id=r.book_id
     WHERE r.state='pending' AND NOT b.is_deleted"
);

const DELETION: &str = projection!(
    "SELECT r.book_id AS id,r.request_revision AS revision,r.owner_user_id AS actor_id,
            b.access_level,r.requested_at AS submitted_at,b.id AS cover_book_id,
            NULL::bigint AS expected_cover_revision,NULL::bigint AS candidate_job_id,
            b.owner_user_id AS book_owner_id
     FROM keys k JOIN book_ordinary_deletion_requests r
       ON r.book_id=k.id AND r.request_revision=k.revision
     JOIN books b ON b.id=r.book_id
     WHERE b.lifecycle_status='pending_deletion'
       AND b.lifecycle_revision=r.request_revision AND NOT b.is_deleted
       AND NOT EXISTS (
           SELECT 1 FROM book_ordinary_deletion_decisions d
           WHERE d.book_id=r.book_id AND d.request_revision=r.request_revision
       )"
);

type CardRow = (
    i64,
    i64,
    Option<i64>,
    bool,
    Option<String>,
    Option<String>,
    i64,
    Option<i64>,
);

impl PgAccounts {
    /// One metadata query for the exact visible page; no per-user or per-book
    /// lookups. A revoked administrator cannot use this private projection.
    /// Missing/stale rows are omitted, not relabeled as deleted accounts.
    pub async fn admin_moderation_card_infos(
        &self,
        session: &[u8; 32],
        kind: ModerationCardKind,
        keys: &[(i64, i64)],
    ) -> Result<ModerationCardInfos, ModerationBooksError> {
        if keys.len() > MAX_CARDS || keys.iter().any(|&(id, revision)| id <= 0 || revision < 0) {
            return Err(ModerationBooksError::Invalid);
        }
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '1000ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        sqlx::query("SET LOCAL lock_timeout = '250ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let (_, administrator) = current_site_reviewer(&mut tx, session).await?;
        if !administrator {
            return Err(ModerationBooksError::Denied);
        }
        let (ids, revisions): (Vec<_>, Vec<_>) = keys.iter().copied().unzip();
        let query = match kind {
            ModerationCardKind::Registration => REGISTRATION,
            ModerationCardKind::Cover => COVER,
            ModerationCardKind::Deletion => DELETION,
        };
        let rows: Vec<CardRow> = sqlx::query_as(query)
            .bind(ids)
            .bind(revisions)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        Ok(rows
            .into_iter()
            .map(
                |(
                    id,
                    revision,
                    actor_id,
                    actor_exists,
                    actor_label,
                    access_level,
                    waiting_seconds,
                    approved_cover_revision,
                )| {
                    (
                        (id, revision),
                        ModerationCardInfo {
                            actor_id,
                            actor_exists,
                            actor_label,
                            access_level,
                            waiting_seconds,
                            approved_cover_revision,
                        },
                    )
                },
            )
            .collect())
    }
}
