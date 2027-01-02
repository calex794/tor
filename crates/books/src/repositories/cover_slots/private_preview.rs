//! Private display of the current review candidate or the last approved slot.
//! Public delivery deliberately continues to use public_variant/public_card_ids.
use super::{PgCoverSlots, PublicCoverKind};
use sqlx::{postgres::PgRow, Row};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PrivateBookCover {
    pub job_id: i64,
    pub storage_key: String,
    pub sha256: [u8; 32],
    pub size_bytes: i64,
    pub pending: bool,
}

// Fixed SQL fragments only. Pending replacements take precedence; rejected,
// superseded and withdrawn jobs cannot displace the still-approved slot.
macro_rules! cover_query {
    ($scope:literal) => {
        concat!(
            "SELECT b.id AS book_id, c.*
    FROM books b
    JOIN LATERAL (
        SELECT j.id AS job_id, v.storage_key, v.content_sha256, v.size_bytes,
               COALESCE(r.state='pending',false) AS pending
        FROM cover_variant_jobs j
        JOIN cover_variants v ON v.job_id=j.id AND v.variant_name=$2
        LEFT JOIN book_cover_review_requests r ON r.job_id=j.id AND r.book_id=b.id
        LEFT JOIN book_cover_slots s ON s.book_id=b.id AND s.job_id=j.id
            AND NOT s.is_withdrawn
        WHERE j.book_id=b.id AND j.actor_user_id=b.owner_user_id AND j.status='done'
          AND ((r.state='pending' AND r.submitted_by_user_id=b.owner_user_id)
            OR (s.job_id IS NOT NULL AND (r.state='approved' OR r.id IS NULL)))
        ORDER BY COALESCE(r.state='pending',false) DESC,j.id DESC LIMIT 1
    ) c ON true
    WHERE b.id=ANY($1::bigint[]) AND NOT b.is_deleted
      AND b.lifecycle_status<>'pending_deletion'",
            $scope
        )
    };
}

const OWNER: &str = cover_query!(" AND b.owner_user_id=$3");
const REGISTRATION: &str = cover_query!(
    " AND b.registration_requires_review
    AND b.visibility_status='pending_moderation'
    AND b.registration_approval_decision_id IS NULL
    AND EXISTS (
        SELECT 1 FROM sessions s
        JOIN users u ON u.id=s.user_id AND u.account_state='active'
        JOIN account_roles role ON role.user_id=u.id AND role.is_active
           AND role.role IN ('moderator','administrator')
        WHERE s.token_hash=$3 AND s.revoked_at IS NULL AND s.expires_at>now()
    )"
);

fn decode(row: PgRow) -> Result<(i64, PrivateBookCover), sqlx::Error> {
    let bad = || sqlx::Error::Protocol("invalid private cover metadata".into());
    let key: String = row.try_get("storage_key")?;
    let size: i64 = row.try_get("size_bytes")?;
    let hash: Vec<u8> = row.try_get("content_sha256")?;
    if !(1..=8 * 1024 * 1024).contains(&size)
        || !key.starts_with("staging/covers/variants/")
        || key.len() > 512
        || key.contains("..")
        || key.contains("//")
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_'))
    {
        return Err(bad());
    }
    Ok((
        row.try_get("book_id")?,
        PrivateBookCover {
            job_id: row.try_get("job_id")?,
            storage_key: key,
            sha256: hash.try_into().map_err(|_| bad())?,
            size_bytes: size,
            pending: row.try_get("pending")?,
        },
    ))
}

impl PgCoverSlots {
    pub async fn owner_view(
        &self,
        actor: i64,
        book: i64,
        kind: PublicCoverKind,
    ) -> Result<Option<PrivateBookCover>, sqlx::Error> {
        sqlx::query(OWNER)
            .bind(vec![book])
            .bind(kind.as_str())
            .bind(actor)
            .fetch_optional(&self.pool)
            .await?
            .map(|row| decode(row).map(|(_, cover)| cover))
            .transpose()
    }

    /// One bounded projection for the private owner list, not one query per card.
    pub async fn owner_cover_ids(
        &self,
        actor: i64,
        ids: &[u64],
    ) -> Result<HashSet<u64>, sqlx::Error> {
        if ids.len() > 100 {
            return Err(sqlx::Error::Protocol(
                "cover projection batch too large".into(),
            ));
        }
        let ids = ids
            .iter()
            .map(|id| i64::try_from(*id))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| sqlx::Error::Protocol("invalid book id".into()))?;
        let rows = sqlx::query(OWNER)
            .bind(ids)
            .bind("card")
            .bind(actor)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(|row| {
                let (id, _) = decode(row)?;
                u64::try_from(id).map_err(|_| sqlx::Error::Protocol("invalid book id".into()))
            })
            .collect()
    }

    /// Independent live-session and role guard, restricted to pending registration.
    pub async fn registration_preview(
        &self,
        session: &[u8; 32],
        book: i64,
    ) -> Result<Option<PrivateBookCover>, sqlx::Error> {
        sqlx::query(REGISTRATION)
            .bind(vec![book])
            .bind("card")
            .bind(session.as_slice())
            .fetch_optional(&self.pool)
            .await?
            .map(|row| decode(row).map(|(_, cover)| cover))
            .transpose()
    }

    pub async fn registration_cover_ids(
        &self,
        session: &[u8; 32],
        ids: &[i64],
    ) -> Result<HashMap<i64, bool>, sqlx::Error> {
        if ids.len() > 40 {
            return Err(sqlx::Error::Protocol(
                "registration projection batch too large".into(),
            ));
        }
        let rows = sqlx::query(REGISTRATION)
            .bind(ids)
            .bind("card")
            .bind(session.as_slice())
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(|row| decode(row).map(|(id, cover)| (id, cover.pending)))
            .collect()
    }
}

/// The route may identify only an existing queue or control-registry item,
/// never an arbitrary storage object. The row and approved slot are revision-bound.
#[derive(Clone, Copy)]
pub enum ModerationCurrentCover {
    Replacement {
        request: i64,
        slot_revision: i64,
    },
    Deletion {
        book: i64,
        request_revision: i64,
        slot_revision: i64,
    },
    Control {
        book: i64,
        visibility_revision: i64,
        slot_revision: i64,
    },
}

macro_rules! moderation_current_query {
    ($scope:literal) => {
        concat!(
            "SELECT b.id AS book_id,j.id AS job_id,v.storage_key,v.content_sha256,
                    v.size_bytes,false AS pending
             FROM books b
             JOIN book_cover_slots c ON c.book_id=b.id AND NOT c.is_withdrawn
             JOIN cover_variant_jobs j ON j.id=c.job_id AND j.book_id=b.id
             JOIN cover_variants v ON v.job_id=j.id AND v.variant_name='card'
             WHERE NOT b.is_deleted AND j.status='done'
               AND j.actor_user_id=b.owner_user_id AND c.revision=$4
               AND EXISTS (
                   SELECT 1 FROM sessions s
                   JOIN users u ON u.id=s.user_id AND u.account_state='active'
                   JOIN account_roles role ON role.user_id=u.id AND role.is_active
                      AND role.role='administrator'
                   WHERE s.token_hash=$1 AND s.revoked_at IS NULL AND s.expires_at>now()
               )",
            $scope
        )
    };
}

const MODERATION_REPLACEMENT: &str = moderation_current_query!(
    " AND EXISTS (
        SELECT 1 FROM book_cover_review_requests r
        WHERE r.id=$2 AND r.book_id=b.id AND r.state='pending'
          AND r.expected_slot_revision=$3 AND r.expected_slot_revision=c.revision
          AND r.job_id<>c.job_id
    )"
);

const MODERATION_DELETION: &str = moderation_current_query!(
    " AND b.id=$2 AND b.lifecycle_status='pending_deletion'
      AND b.lifecycle_revision=$3 AND EXISTS (
        SELECT 1 FROM book_ordinary_deletion_requests r
        WHERE r.book_id=b.id AND r.request_revision=$3
          AND NOT EXISTS (
              SELECT 1 FROM book_ordinary_deletion_decisions d
              WHERE d.book_id=r.book_id AND d.request_revision=r.request_revision
          )
    )"
);

const MODERATION_CONTROL: &str = moderation_current_query!(
    " AND b.id=$2 AND b.visibility_status_revision=$3"
);

impl PgCoverSlots {
    /// Private approved variant for a live administrator and an exact registry
    /// or pending queue row. Never use public visibility as an administrative ACL.
    /// Call again after reading bytes to reject revoked/stale previews.
    pub async fn moderation_current_preview(
        &self,
        session: &[u8; 32],
        scope: ModerationCurrentCover,
    ) -> Result<Option<PrivateBookCover>, sqlx::Error> {
        let (query, id, revision, slot_revision) = match scope {
            ModerationCurrentCover::Replacement {
                request,
                slot_revision,
            } => (
                MODERATION_REPLACEMENT,
                request,
                slot_revision,
                slot_revision,
            ),
            ModerationCurrentCover::Deletion {
                book,
                request_revision,
                slot_revision,
            } => (MODERATION_DELETION, book, request_revision, slot_revision),
            ModerationCurrentCover::Control {
                book,
                visibility_revision,
                slot_revision,
            } => (MODERATION_CONTROL, book, visibility_revision, slot_revision),
        };
        if id <= 0 || revision <= 0 || slot_revision <= 0 {
            return Ok(None);
        }
        sqlx::query(query)
            .bind(session.as_slice())
            .bind(id)
            .bind(revision)
            .bind(slot_revision)
            .fetch_optional(&self.pool)
            .await?
            .map(|row| decode(row).map(|(_, cover)| cover))
            .transpose()
    }
}
