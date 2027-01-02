//! Private, read-only administrator book control registry. Existing decisions
//! and the independent moderator queue retain their own write/read contracts.
use super::{
    moderation_books::{current_site_reviewer, ModerationBooksError},
    PgAccounts,
};

#[derive(Clone, Copy)]
pub struct ControlFilters<'a> {
    pub before: Option<i64>,
    pub after: Option<i64>,
    pub search: Option<&'a str>,
    pub status: Option<&'a str>,
    pub hold: Option<bool>,
    pub level: Option<&'a str>,
    pub oldest_first: bool,
    pub size: i64,
}

impl ControlFilters<'_> {
    /// Validate the same typed filters before listing or retaining a return URL.
    pub fn validate(&self) -> Result<(), ModerationBooksError> {
        if self.before.is_some_and(|id| id <= 0)
            || self.after.is_some_and(|id| id <= 0)
            || (self.before.is_some() && self.after.is_some())
            || !matches!(self.size, 20 | 50 | 100)
            || self
                .search
                .is_some_and(|q| q.len() > 120 || q.contains('\0'))
            || self.status.is_some_and(|s| {
                !matches!(s, "active" | "hidden" | "pending_moderation" | "blocked")
            })
            || self
                .level
                .is_some_and(|s| !matches!(s, "basic" | "adult" | "pro_adult" | "legacy"))
        {
            return Err(ModerationBooksError::Invalid);
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
pub struct ControlBook {
    pub id: i64,
    pub title: String,
    pub visibility: String,
    pub visibility_status: String,
    pub visibility_status_revision: i64,
    pub admin_hold: bool,
    pub lifecycle_status: String,
    pub access_level: Option<String>,
    pub owner_user_id: Option<i64>,
    pub owner_exists: bool,
    pub owner_name: Option<String>,
    pub approved_by_user_id: Option<i64>,
    pub reviewer_exists: bool,
    pub approved_by_name: Option<String>,
    pub registration_requires_review: bool,
    pub registration_approved: bool,
    pub approved_cover_revision: Option<i64>,
}

pub struct ControlPage {
    pub rows: Vec<ControlBook>,
    pub has_previous: bool,
    pub has_next: bool,
}

macro_rules! control_query {
    ($comparison:literal, $direction:literal) => {
        concat!(
            "WITH page AS (
                SELECT b.id,b.title,b.visibility,b.visibility_status,b.visibility_status_revision,
                       b.admin_hold,b.lifecycle_status,b.access_level,b.owner_user_id,
                       u.id IS NOT NULL AS owner_exists,
                       CASE WHEN s.handle IS NOT NULL THEN '@'||s.handle
                            WHEN strpos(lower(u.display_name),u.email_normalized)=0
                            THEN u.display_name END AS owner_name,
                       b.registration_requires_review,b.registration_approval_decision_id
                FROM books b
                LEFT JOIN users u ON u.id=b.owner_user_id
                LEFT JOIN account_settings s ON s.user_id=u.id
                WHERE NOT b.is_deleted
                  AND ($1::bigint IS NULL OR b.id ", $comparison, " $1)
                  AND ($2::text IS NULL OR b.id=$7 OR b.owner_user_id=$7
                       OR position(lower($2) in lower(b.title))>0
                       OR position(lower($2) in lower(CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0 THEN u.display_name END))>0
                       OR position(lower(NULLIF(ltrim($2,'@'),'')) in lower(s.handle))>0)
                  AND ($3::text IS NULL OR b.visibility_status=$3)
                  AND ($4::boolean IS NULL OR b.admin_hold=$4)
                  AND ($5::text IS NULL OR b.access_level=$5
                       OR ($5='legacy' AND b.access_level IS NULL))
                ORDER BY b.id ", $direction, " LIMIT $6
            )
            SELECT p.id,p.title,p.visibility,p.visibility_status,p.visibility_status_revision,
                   p.admin_hold,p.lifecycle_status,p.access_level,p.owner_user_id,
                   p.owner_exists,p.owner_name,d.reviewer_user_id AS approved_by_user_id,
                   r.id IS NOT NULL AS reviewer_exists,
                   CASE WHEN rs.handle IS NOT NULL THEN '@'||rs.handle
                        WHEN strpos(lower(r.display_name),r.email_normalized)=0
                        THEN r.display_name END AS approved_by_name,
                   p.registration_requires_review,
                   p.registration_approval_decision_id IS NOT NULL AS registration_approved,
                   CASE WHEN v.job_id IS NOT NULL THEN c.revision END AS approved_cover_revision
            FROM page p
            LEFT JOIN book_registration_decisions d
              ON d.id=p.registration_approval_decision_id AND d.book_id=p.id AND d.outcome='approved'
            LEFT JOIN users r ON r.id=d.reviewer_user_id
            LEFT JOIN account_settings rs ON rs.user_id=r.id
            LEFT JOIN book_cover_slots c ON c.book_id=p.id AND NOT c.is_withdrawn AND c.revision>0
            LEFT JOIN cover_variant_jobs j ON j.id=c.job_id AND j.book_id=p.id
                 AND j.actor_user_id=p.owner_user_id AND j.status='done'
            LEFT JOIN cover_variants v ON v.job_id=j.id AND v.variant_name='card'
            ORDER BY p.id ", $direction
        )
    };
}

const DESC: &str = control_query!("<", "DESC");
const ASC: &str = control_query!(">", "ASC");

impl PgAccounts {
    /// Filter before the bounded keyset page. The identity and approved-cover
    /// metadata joins are part of the same query, never a lookup per card.
    pub async fn administrator_book_control(
        &self,
        session: &[u8; 32],
        filters: ControlFilters<'_>,
    ) -> Result<ControlPage, ModerationBooksError> {
        filters.validate()?;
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
        let (_, admin) = current_site_reviewer(&mut tx, session).await?;
        if !admin {
            return Err(ModerationBooksError::Denied);
        }
        let backwards = filters.after.is_some();
        let query = if filters.oldest_first != backwards {
            ASC
        } else {
            DESC
        };
        let search = filters.search.map(str::trim).filter(|q| !q.is_empty());
        let search_id = search
            .and_then(|q| q.parse::<i64>().ok())
            .filter(|id| *id > 0);
        let mut rows: Vec<ControlBook> = sqlx::query_as(query)
            .bind(filters.before.or(filters.after))
            .bind(search)
            .bind(filters.status)
            .bind(filters.hold)
            .bind(filters.level)
            .bind(filters.size + 1)
            .bind(search_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let size = filters.size as usize;
        let extra = rows.len() > size;
        rows.truncate(size);
        if backwards {
            rows.reverse();
        }
        Ok(ControlPage {
            rows,
            has_previous: if backwards {
                extra
            } else {
                filters.before.is_some()
            },
            has_next: if backwards {
                filters.after.is_some()
            } else {
                extra
            },
        })
    }
}
