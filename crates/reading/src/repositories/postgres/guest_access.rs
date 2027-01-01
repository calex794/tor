//! Metadata-only current FREE decision. Not a source grant or a cached ACL.
//! Full-body/source queries must embed the same predicate before selecting
//! bytes and recheck after storage I/O. No reader route calls this port yet.
use super::{map_db, positive_id, PgReader, ReadingError};
use sqlx::Row;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentFreeText {
    /// Ordinary public full text; guest policy and age tier allow it.
    FullOpen,
    /// Existing age-gated full text, with an eligible live session.
    FullAuthenticated,
    /// Login-preview beyond N: full delivery must be same-origin.
    FullRestricted,
    GuestExcerpt {
        percent: u8,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrentFreeDecision {
    pub book_id: u64,
    pub chapter_id: u64,
    pub version_id: u64,
    pub policy_revision: i64,
    pub text: CurrentFreeText,
}

impl PgReader {
    /// Resolve live current publication, ACL and session in one statement.
    /// No source bytes, derivative, object keys or signed URLs are selected.
    /// A positive result is never reusable as authorization for later I/O.
    pub async fn current_free_decision(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentFreeDecision>, ReadingError> {
        let Ok(id) = i64::try_from(id) else {
            return Ok(None);
        };
        if id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT b.id AS book_id,c.id AS chapter_id,p.version_id,
                    b.guest_policy_revision,b.guest_preview_percent,
                    tor_book_current_free_decision(
                    b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id,$2::bytea,
                    auth_read_free_decision(
                        b.guest_read_mode,b.guest_open_through_chapter_no,
                        b.guest_preview_percent,b.guest_policy_revision,
                        c.chapter_no,b.access_level,$2::bytea
                    )
                 ) AS decision
             FROM chapters c
             JOIN books b ON b.id=c.book_id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
             WHERE c.id=$1 AND c.visibility='public' AND c.access_level='free'
               AND c.price_amount=0 AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted",
        )
        .bind(id)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .fetch_optional(&self.pool)
        .await
        .map_err(map_db)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let decision: Option<String> = row.try_get("decision").map_err(map_db)?;
        let text = match decision.as_deref() {
            None => return Ok(None),
            Some("full_open") => CurrentFreeText::FullOpen,
            Some("full_authenticated") => CurrentFreeText::FullAuthenticated,
            Some("full_restricted") => CurrentFreeText::FullRestricted,
            Some("guest_excerpt") => {
                let percent: i16 = row.try_get("guest_preview_percent").map_err(map_db)?;
                let percent = match percent {
                    10 | 20 | 30 | 50 => {
                        u8::try_from(percent).map_err(|_| ReadingError::Unavailable)?
                    }
                    _ => return Err(ReadingError::Unavailable),
                };
                CurrentFreeText::GuestExcerpt { percent }
            }
            Some(_) => return Err(ReadingError::Unavailable),
        };
        let policy_revision: i64 = row.try_get("guest_policy_revision").map_err(map_db)?;
        if policy_revision < 0 {
            return Err(ReadingError::Unavailable);
        }
        Ok(Some(CurrentFreeDecision {
            book_id: positive_id(row.try_get("book_id").map_err(map_db)?)?,
            chapter_id: positive_id(row.try_get("chapter_id").map_err(map_db)?)?,
            version_id: positive_id(row.try_get("version_id").map_err(map_db)?)?,
            policy_revision,
            text,
        }))
    }
}
