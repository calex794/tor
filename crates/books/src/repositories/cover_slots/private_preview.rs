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
const SELECT: &str = "SELECT b.id AS book_id, c.*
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
      AND b.lifecycle_status<>'pending_deletion'";

const OWNER: &str = " AND b.owner_user_id=$3";
const REGISTRATION: &str = " AND b.registration_requires_review
    AND b.visibility_status='pending_moderation'
    AND b.registration_approval_decision_id IS NULL
    AND EXISTS (
        SELECT 1 FROM sessions s
        JOIN users u ON u.id=s.user_id AND u.account_state='active'
        JOIN account_roles role ON role.user_id=u.id AND role.is_active
           AND role.role IN ('moderator','administrator')
        WHERE s.token_hash=$3 AND s.revoked_at IS NULL AND s.expires_at>now()
    )";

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
        || !key.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_')
        })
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
        let sql = format!("{SELECT}{OWNER}");
        sqlx::query(&sql)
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
            return Err(sqlx::Error::Protocol("cover projection batch too large".into()));
        }
        let ids = ids
            .iter()
            .map(|id| i64::try_from(*id))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| sqlx::Error::Protocol("invalid book id".into()))?;
        let sql = format!("{SELECT}{OWNER}");
        let rows = sqlx::query(&sql)
            .bind(ids)
            .bind("card")
            .bind(actor)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(|row| {
                let (id, _) = decode(row)?;
                u64::try_from(id)
                    .map_err(|_| sqlx::Error::Protocol("invalid book id".into()))
            })
            .collect()
    }

    /// Independent live-session and role guard, restricted to pending registration.
    pub async fn registration_preview(
        &self,
        session: &[u8; 32],
        book: i64,
    ) -> Result<Option<PrivateBookCover>, sqlx::Error> {
        let sql = format!("{SELECT}{REGISTRATION}");
        sqlx::query(&sql)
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
            return Err(sqlx::Error::Protocol("registration projection batch too large".into()));
        }
        let sql = format!("{SELECT}{REGISTRATION}");
        let rows = sqlx::query(&sql)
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
