//! AUTH-READ-04a: live anonymous FULL candidates, not an indexing grant.
//! The HTTP/SEO publication path must additionally prove verified full
//! delivery for this exact edition and revision before publishing metadata.
use super::{PgSearch, SearchError, SEO_PUBLIC_BOOK_GATE, SEO_PUBLIC_FREE_GATE};

const CHAPTERS_PER_BUCKET: i64 = 10_000;

/// The exact current metadata identity to recheck after verified source I/O.
/// No body, source reference, cookie, grant or indexability claim is exposed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SeoChapterCandidate {
    pub chapter_id: u64,
    pub book_id: u64,
    pub version_id: u64,
    pub policy_revision: i64,
}

impl PgSearch {
    /// An exact-id lookup and the bounded bucket use the same live predicate.
    /// No authenticated viewer scope is permitted to influence SEO.
    pub async fn seo_guest_full_chapter_candidate(
        &self,
        chapter_id: u64,
    ) -> Result<Option<SeoChapterCandidate>, SearchError> {
        let id = i64::try_from(chapter_id).map_err(|_| SearchError::Invalid)?;
        let mut rows = self.seo_guest_full_candidates_between(id, id).await?;
        Ok(rows.pop())
    }

    /// Stable numeric ranges, at most 10,000 chapter identities each.
    /// This is a candidate projection only, not a mounted sitemap.
    pub async fn seo_guest_full_chapter_candidates_in_bucket(
        &self,
        bucket: u32,
    ) -> Result<Vec<SeoChapterCandidate>, SearchError> {
        let first = i64::from(bucket) * CHAPTERS_PER_BUCKET + 1;
        let last = first + CHAPTERS_PER_BUCKET - 1;
        self.seo_guest_full_candidates_between(first, last).await
    }

    async fn seo_guest_full_candidates_between(
        &self,
        first: i64,
        last: i64,
    ) -> Result<Vec<SeoChapterCandidate>, SearchError> {
        if self.viewer_digest.is_some()
            || first <= 0
            || last < first
            || last - first >= CHAPTERS_PER_BUCKET
        {
            return Err(SearchError::Invalid);
        }
        // A qualifying chapter itself proves the existing book-side released
        // FREE content condition. Do not query another chapter per candidate.
        // All interpolated SQL is fixed; numeric identities are bound.
        let sql = format!(
            "SELECT c.id,b.id,p.version_id,b.guest_policy_revision {}
             AND c.id >= $1 AND c.id <= $2 ORDER BY c.id",
            live_guest_chapter_from("")
        );
        let rows: Vec<(i64, i64, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(first)
            .bind(last)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter()
            .map(|(chapter, book, version, revision)| {
                if chapter <= 0 || book <= 0 || version <= 0 || revision < 0 {
                    return Err(SearchError::Unavailable);
                }
                Ok(SeoChapterCandidate {
                    chapter_id: u64::try_from(chapter).map_err(|_| SearchError::Unavailable)?,
                    book_id: u64::try_from(book).map_err(|_| SearchError::Unavailable)?,
                    version_id: u64::try_from(version).map_err(|_| SearchError::Unavailable)?,
                    policy_revision: revision,
                })
            })
            .collect()
    }
}

/// Reuse the existing F/C guest-full intersection. The optional joins are
/// static, reviewed SQL fragments in F's repository, never request input.
///
/// SEO_PUBLIC_BOOK_GATE already requires basic age tier and this repository
/// rejects viewer scope. For a NULL session digest, the canonical C decision
/// is full_open exactly when the basic tier and auth_read_guest_extent='full'
/// hold. Use the same immutable extent function directly: avoid invoking the
/// session/account lookup function once per candidate on large sitemap scans.
/// The PG parity test checks invalid/null inputs as well as valid policies.
pub(super) fn live_guest_chapter_from(extra_joins: &str) -> String {
    format!(
        "FROM chapters c
         JOIN books b ON b.id=c.book_id
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
         {extra_joins}
         WHERE {SEO_PUBLIC_BOOK_GATE}
           AND {SEO_PUBLIC_FREE_GATE}
           AND b.lifecycle_status<>'ordinary_deleted'
           AND auth_read_guest_extent(
                b.guest_read_mode,b.guest_open_through_chapter_no,
                b.guest_preview_percent,b.guest_policy_revision,c.chapter_no
           )='full'"
    )
}
