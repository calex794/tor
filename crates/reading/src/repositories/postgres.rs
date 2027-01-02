//! SQL-level public book and chapter visibility; raw versions are never returned by ID.
use crate::services::{
    toc::{TocCursor, MAX_PAGE_SIZE},
    PublicBookPage, PublicBookPresentation, PublicChapterLink, PublicChapterPage,
    PublicPaidChapterPreview, PublicReadingRepository, ReadingError,
};
use async_trait::async_trait;
use sqlx::{postgres::PgPoolOptions, PgPool, Row};
use std::time::Duration;

#[derive(Clone)]
pub struct PgReader {
    pool: PgPool,
}

impl PgReader {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        // Catalog (3 connections) + reader (2) fit tor_app's 6-connection cap.
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        let role: String = sqlx::query_scalar("SELECT current_user")
            .fetch_one(&pool)
            .await?;
        if role != "tor_app" {
            return Err(sqlx::Error::Protocol(
                "Public reader must use the restricted tor_app role".into(),
            ));
        }
        let reader = Self::new(pool);
        reader.probe().await?;
        Ok(reader)
    }

    pub async fn probe(&self) -> Result<(), sqlx::Error> {
        sqlx::query(
            "SELECT c.id, v.body_markdown FROM chapters c \
             JOIN chapter_publications p ON p.chapter_id = c.id \
             JOIN chapter_versions v ON v.id = p.version_id AND v.chapter_id = c.id \
             JOIN books b ON b.id = c.book_id \
             WHERE b.visibility='public' AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted \
             AND c.visibility='public' AND c.access_level='free' \
             AND NOT c.admin_hold AND NOT c.is_deleted LIMIT 0",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn map_db(_: sqlx::Error) -> ReadingError {
    ReadingError::Unavailable
}

fn positive_id(value: i64) -> Result<u64, ReadingError> {
    u64::try_from(value)
        .ok()
        .filter(|id| *id > 0)
        .ok_or(ReadingError::Unavailable)
}

impl PgReader {
    /// S005: metadata for an already-public, released paid chapter.
    /// Never select version data, body text, object keys or purchases here.
    /// Anonymous callers see only basic books; eligibility is checked in SQL.
    pub async fn public_paid_chapter_preview(
        &self,
        id: u64,
    ) -> Result<Option<PublicPaidChapterPreview>, ReadingError> {
        self.public_paid_chapter_preview_for_session(id, None).await
    }

    pub async fn public_paid_chapter_preview_for_session(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<PublicPaidChapterPreview>, ReadingError> {
        self.paid_chapter_preview_in_scope(id, session_digest, false)
            .await
    }

    /// The canonical reader can offer a paid chapter during a verified
    /// pending removal. Public API/SEO queries stay discovery-closed.
    pub async fn direct_paid_chapter_preview_for_session(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<PublicPaidChapterPreview>, ReadingError> {
        self.paid_chapter_preview_in_scope(id, session_digest, true)
            .await
    }

    async fn paid_chapter_preview_in_scope(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
        allow_pending: bool,
    ) -> Result<Option<PublicPaidChapterPreview>, ReadingError> {
        let Ok(id) = i64::try_from(id) else {
            return Ok(None);
        };
        if id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT b.id AS book_id, b.title AS book_title, \
                    c.chapter_no, c.title AS chapter_title, c.price_amount \
             FROM chapters c \
             JOIN books b ON b.id = c.book_id \
             JOIN chapter_publications p ON p.chapter_id = c.id \
             JOIN chapter_versions v ON v.id = p.version_id AND v.chapter_id = c.id \
             WHERE c.id = $1 AND ((b.visibility='public' AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')) OR ($3::boolean AND b.lifecycle_status='pending_deletion' \
               AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id) \
               AND ($2::bytea IS NULL OR EXISTS ( \
                   SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id \
                   WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL \
                     AND s.expires_at>now() AND u.account_state='active' \
               )))) \
               AND b.visibility_status='active' AND NOT b.admin_hold \
               AND NOT b.is_deleted AND c.visibility = 'public' \
               AND c.access_level = 'paid' AND NOT c.admin_hold AND NOT c.is_deleted \
               AND (c.reader_released_at IS NULL OR c.reader_released_at <= now()) \
             AND (b.access_level = 'basic' OR EXISTS ( \
                 SELECT 1 FROM sessions sess JOIN users acct ON acct.id=sess.user_id \
                 WHERE sess.token_hash=$2::bytea AND sess.revoked_at IS NULL \
                   AND sess.expires_at>now() AND acct.account_state='active' \
                   AND ((b.access_level='adult' AND acct.adult_enabled) \
                     OR (b.access_level='pro_adult' AND EXISTS ( \
                        SELECT 1 FROM user_level_grants ag \
                        WHERE ag.user_id=acct.id AND ag.level='pro_adult' \
                          AND ag.is_active))) \
             ))",
        )
        .bind(id)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .bind(allow_pending)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_db)?;
        row.map(|row| {
            Ok(PublicPaidChapterPreview {
                book_id: positive_id(row.try_get("book_id").map_err(map_db)?)?,
                book_title: row.try_get("book_title").map_err(map_db)?,
                chapter_no: row.try_get("chapter_no").map_err(map_db)?,
                chapter_title: row.try_get("chapter_title").map_err(map_db)?,
                price_minor: row.try_get("price_amount").map_err(map_db)?,
            })
        })
        .transpose()
    }

    pub async fn public_book_page(
        &self,
        id: u64,
        limit: u16,
        after: Option<&str>,
    ) -> Result<Option<PublicBookPage>, ReadingError> {
        self.public_book_page_for_session(id, limit, after, None)
            .await
    }

    pub async fn public_book_page_for_session(
        &self,
        id: u64,
        limit: u16,
        after: Option<&str>,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<PublicBookPage>, ReadingError> {
        Ok(self
            .public_book_page_with_presentation_for_session(id, limit, after, session_digest)
            .await?
            .map(|(page, _)| page))
    }

    pub async fn public_book_page_with_presentation_for_session(
        &self,
        id: u64,
        limit: u16,
        after: Option<&str>,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<(PublicBookPage, PublicBookPresentation)>, ReadingError> {
        self.book_page_in_scope(id, limit, after, session_digest, false)
            .await
    }

    /// Direct pending-removal view, not a discovery surface. An exact
    /// unresolved request and the normal age gate are checked in both reads.
    /// A presented session must still be live; basic metadata permits guests.
    pub async fn pending_book_page_for_session(
        &self,
        id: u64,
        limit: u16,
        after: Option<&str>,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<(PublicBookPage, PublicBookPresentation)>, ReadingError> {
        self.book_page_in_scope(id, limit, after, session_digest, true)
            .await
    }

    /// Authenticated purchase/bookmark prompts can resolve public Books or
    /// verified pending-removal Books without restoring public visibility.
    pub async fn direct_book_page_for_session(
        &self,
        id: u64,
        limit: u16,
        after: Option<&str>,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<PublicBookPage>, ReadingError> {
        if let Some(book) = self
            .public_book_page_for_session(id, limit, after, session_digest)
            .await?
        {
            return Ok(Some(book));
        }
        Ok(self
            .pending_book_page_for_session(id, limit, after, session_digest)
            .await?
            .map(|(book, _)| book))
    }

    async fn book_page_in_scope(
        &self,
        id: u64,
        limit: u16,
        after: Option<&str>,
        session_digest: Option<&[u8; 32]>,
        pending_only: bool,
    ) -> Result<Option<(PublicBookPage, PublicBookPresentation)>, ReadingError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(ReadingError::InvalidPage);
        }
        let (cursor, expected_revision) = match after {
            Some(raw) => TocCursor::parse_at_revision(raw).ok_or(ReadingError::InvalidPage)?,
            None => (
                TocCursor {
                    chapter_no: 0,
                    chapter_id: 0,
                },
                0,
            ),
        };
        let Ok(id) = i64::try_from(id) else {
            return Ok(None);
        };
        if id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT b.id, b.title, b.target_language, b.author_name, b.genres, b.description, \
                    b.original_title, b.alt_titles, b.original_language, b.release_year, \
                    b.catalog_section, b.project_status, b.access_level, b.tags, b.fandoms, \
                    CASE WHEN EXISTS (SELECT 1 FROM book_members m \
                        WHERE m.book_id=b.id AND m.user_id=b.owner_user_id \
                          AND m.role='owner' AND m.is_active) \
                        THEN b.owner_user_id END AS creator_user_id, \
                    b.chapter_display_order_revision FROM books b \
             WHERE b.id = $1 \
               AND ((NOT $3::boolean AND (b.visibility='public' AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted'))) OR ($3::boolean AND b.lifecycle_status='pending_deletion' \
               AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id) \
               AND ($2::bytea IS NULL OR EXISTS ( \
                   SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id \
                   WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL \
                     AND s.expires_at>now() AND u.account_state='active' \
               )))) \
               AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted \
             AND (b.access_level = 'basic' OR EXISTS ( \
                 SELECT 1 FROM sessions sess JOIN users acct ON acct.id=sess.user_id \
                 WHERE sess.token_hash=$2::bytea AND sess.revoked_at IS NULL \
                   AND sess.expires_at>now() AND acct.account_state='active' \
                   AND ((b.access_level='adult' AND acct.adult_enabled) \
                     OR (b.access_level='pro_adult' AND EXISTS ( \
                        SELECT 1 FROM user_level_grants ag \
                        WHERE ag.user_id=acct.id AND ag.level='pro_adult' \
                          AND ag.is_active))) \
             ))",
        )
        .bind(id)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .bind(pending_only)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_db)?;
        let Some(book) = row else {
            return Ok(None);
        };
        let revision: i64 = book
            .try_get("chapter_display_order_revision")
            .map_err(map_db)?;
        if after.is_some() && expected_revision != revision {
            return Err(ReadingError::InvalidPage);
        }
        // Recheck the parent state in the chapter query, not just in the first query.
        let rows = sqlx::query(
            "SELECT c.id, c.chapter_no, c.title, c.access_level, c.price_amount, \
                    EXISTS (SELECT 1 FROM sessions sess \
                    JOIN users acct ON acct.id=sess.user_id AND acct.account_state='active' \
                    JOIN reader_chapter_completions finished ON finished.user_id=acct.id \
                    AND finished.book_id=c.book_id AND finished.chapter_id=c.id \
                    WHERE sess.token_hash=$5::bytea AND sess.revoked_at IS NULL \
                    AND sess.expires_at>now()) AS completed FROM chapters AS c \
             JOIN books AS b ON b.id = c.book_id \
             JOIN chapter_publications AS p ON p.chapter_id = c.id \
             JOIN chapter_versions AS v ON v.id = p.version_id AND v.chapter_id = c.id \
             WHERE c.book_id = $1 \
               AND ((NOT $7::boolean AND (b.visibility='public' AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted'))) OR ($7::boolean AND b.lifecycle_status='pending_deletion' \
               AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id) \
               AND ($5::bytea IS NULL OR EXISTS ( \
                   SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id \
                   WHERE s.token_hash=$5::bytea AND s.revoked_at IS NULL \
                     AND s.expires_at>now() AND u.account_state='active' \
               )))) \
               AND b.visibility_status='active' AND NOT b.admin_hold \
               AND NOT b.is_deleted AND c.visibility = 'public' \
               AND NOT c.admin_hold AND NOT c.is_deleted \
               AND (c.reader_released_at IS NULL OR c.reader_released_at <= now()) \
               AND b.chapter_display_order_revision=$6 \
               AND COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) > \
                   CASE WHEN $3=0 THEN 0 ELSE ( \
                       SELECT COALESCE(edge.display_order_key,edge.chapter_no::BIGINT * 4294967296) \
                       FROM chapters edge WHERE edge.id=$3 AND edge.book_id=$1 AND edge.chapter_no=$2 \
                   ) END \
             AND (b.access_level = 'basic' OR EXISTS ( \
                 SELECT 1 FROM sessions sess JOIN users acct ON acct.id=sess.user_id \
                 WHERE sess.token_hash=$5::bytea AND sess.revoked_at IS NULL \
                   AND sess.expires_at>now() AND acct.account_state='active' \
                   AND ((b.access_level='adult' AND acct.adult_enabled) \
                     OR (b.access_level='pro_adult' AND EXISTS ( \
                        SELECT 1 FROM user_level_grants ag \
                        WHERE ag.user_id=acct.id AND ag.level='pro_adult' \
                          AND ag.is_active))) \
             )) \
             ORDER BY COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) LIMIT $4",
        )
        .bind(id)
        .bind(cursor.chapter_no)
        .bind(cursor.chapter_id)
        .bind(i64::from(limit) + 1)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .bind(revision)
        .bind(pending_only)
        .fetch_all(&self.pool)
        .await
        .map_err(map_db)?;
        let mut completed_chapter_ids = Vec::new();
        for row in rows.iter().take(usize::from(limit)) {
            if row.try_get::<bool, _>("completed").map_err(map_db)? {
                completed_chapter_ids.push(positive_id(row.try_get("id").map_err(map_db)?)?);
            }
        }
        let mut chapters = rows
            .into_iter()
            .map(|row| {
                Ok(PublicChapterLink {
                    id: positive_id(row.try_get("id").map_err(map_db)?)?,
                    number: row.try_get("chapter_no").map_err(map_db)?,
                    title: row.try_get("title").map_err(map_db)?,
                    is_paid: row.try_get::<String, _>("access_level").map_err(map_db)? == "paid",
                    price_minor: row.try_get("price_amount").map_err(map_db)?,
                })
            })
            .collect::<Result<Vec<_>, ReadingError>>()?;
        let has_more = chapters.len() > usize::from(limit);
        chapters.truncate(usize::from(limit));
        let next_cursor = if has_more {
            chapters
                .last()
                .map(|chapter| TocCursor::encode_at_revision(chapter.number, chapter.id, revision))
        } else {
            None
        };
        let presentation = PublicBookPresentation {
            original_title: book.try_get("original_title").map_err(map_db)?,
            alternative_titles: book.try_get("alt_titles").map_err(map_db)?,
            original_language: book.try_get("original_language").map_err(map_db)?,
            release_year: book.try_get("release_year").map_err(map_db)?,
            catalog_section: book.try_get("catalog_section").map_err(map_db)?,
            project_status: book.try_get("project_status").map_err(map_db)?,
            access_level: book.try_get("access_level").map_err(map_db)?,
            tags: book.try_get("tags").map_err(map_db)?,
            fandoms: book.try_get("fandoms").map_err(map_db)?,
            creator_user_id: book.try_get("creator_user_id").map_err(map_db)?,
            completed_chapter_ids,
        };
        let page = PublicBookPage {
            id: positive_id(book.try_get("id").map_err(map_db)?)?,
            title: book.try_get("title").map_err(map_db)?,
            language: book.try_get("target_language").map_err(map_db)?,
            author_name: book.try_get("author_name").map_err(map_db)?,
            genres: book.try_get("genres").map_err(map_db)?,
            description: book.try_get("description").map_err(map_db)?,
            chapters,
            next_cursor,
        };
        Ok(Some((page, presentation)))
    }
}

impl PgReader {
    pub async fn public_chapter_for_session(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<PublicChapterPage>, ReadingError> {
        Ok(self
            .public_chapter_with_transport_for_session(id, session_digest)
            .await?
            .map(|(chapter, _)| chapter))
    }

    /// Authenticated direct progress uses the same edition scope as the reader.
    /// Public API and SEO callers keep public_chapter_for_session.
    pub async fn direct_chapter_for_session(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<PublicChapterPage>, ReadingError> {
        if let Some(chapter) = self.public_chapter_for_session(id, session_digest).await? {
            return Ok(Some(chapter));
        }
        Ok(self
            .pending_chapter_with_transport_for_session(id, session_digest)
            .await?
            .map(|(chapter, _)| chapter))
    }

    /// The transport flag comes from the same authorized full-text snapshot.
    /// No preflight query or client flag can grant full reading.
    pub async fn public_chapter_with_transport_for_session(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<(PublicChapterPage, bool)>, ReadingError> {
        self.free_chapter_in_scope(id, session_digest, false).await
    }

    /// The canonical reader alone may open a verified pending-removal Book.
    /// Open-policy guests can read inline text, never a bodyless storage
    /// shell. Pending S3 transport still requires the live-session gate.
    pub async fn pending_chapter_with_transport_for_session(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<(PublicChapterPage, bool)>, ReadingError> {
        self.free_chapter_in_scope(id, session_digest, true).await
    }

    async fn free_chapter_in_scope(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
        pending_only: bool,
    ) -> Result<Option<(PublicChapterPage, bool)>, ReadingError> {
        let Ok(id) = i64::try_from(id) else {
            return Ok(None);
        };
        if id <= 0 {
            return Ok(None);
        }
        // Access predicates must be in the SAME SQL query that selects the text.
        // Never rely on filtering navigation links, the homepage or an earlier request.
        let row = sqlx::query(
            "SELECT b.id AS book_id, b.title AS book_title, (b.lifecycle_status='completed') AS book_completed, \
                    c.title AS chapter_title, p.version_id, v.version_no, COALESCE(v.body_markdown,'') AS body_markdown, \
                    (SELECT prior.id FROM chapters prior \
                     JOIN chapter_publications pp ON pp.chapter_id = prior.id \
                     JOIN chapter_versions pv ON pv.id = pp.version_id AND pv.chapter_id = prior.id \
                     WHERE prior.book_id = c.book_id \
                       AND COALESCE(prior.display_order_key,prior.chapter_no::BIGINT * 4294967296) \
                           < COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) \
                       AND prior.visibility = 'public' AND prior.access_level = 'free' \
                       AND NOT prior.admin_hold AND NOT prior.is_deleted \
                       AND (prior.reader_released_at IS NULL OR prior.reader_released_at <= now()) \
                     ORDER BY COALESCE(prior.display_order_key,prior.chapter_no::BIGINT * 4294967296) DESC LIMIT 1) AS previous_chapter_id, \
                    (acl.decision='full_restricted') AS requires_same_origin, \
                    next_public.id AS next_chapter_id, \
                    COALESCE(next_public.access_level = 'paid', FALSE) AS next_chapter_is_paid \
             FROM chapters AS c \
             JOIN books AS b ON b.id = c.book_id \
             JOIN chapter_publications AS p ON p.chapter_id = c.id \
             JOIN chapter_versions AS v ON v.id = p.version_id AND v.chapter_id = c.id \
             CROSS JOIN LATERAL ( \
                 SELECT CASE WHEN $3::boolean AND $2::bytea IS NULL \
                       AND NULLIF(v.body_markdown,'') IS NOT NULL \
                       AND auth_read_free_decision(b.guest_read_mode,b.guest_open_through_chapter_no, \
                           b.guest_preview_percent,b.guest_policy_revision,c.chapter_no,b.access_level,NULL::bytea)='full_open' \
                    THEN 'full_restricted' \
                    ELSE tor_book_current_free_decision(\
                    b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id,$2::bytea,\
                    auth_read_free_decision( \
                   b.guest_read_mode,b.guest_open_through_chapter_no, \
                   b.guest_preview_percent,b.guest_policy_revision, \
                   c.chapter_no,b.access_level,$2::bytea \
                 )\
                 ) END AS decision \
             ) AS acl \
             LEFT JOIN LATERAL ( \
                SELECT following.id, following.access_level FROM chapters following \
                JOIN chapter_publications fp ON fp.chapter_id = following.id \
                JOIN chapter_versions fv ON fv.id = fp.version_id AND fv.chapter_id = following.id \
                WHERE following.book_id = c.book_id \
                  AND COALESCE(following.display_order_key,following.chapter_no::BIGINT * 4294967296) \
                      > COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) \
                  AND following.visibility = 'public' AND NOT following.admin_hold \
                  AND NOT following.is_deleted \
                  AND (following.reader_released_at IS NULL OR following.reader_released_at <= now()) \
                ORDER BY COALESCE(following.display_order_key,following.chapter_no::BIGINT * 4294967296) LIMIT 1 \
             ) AS next_public ON TRUE \
             WHERE c.id = $1 AND b.id=(SELECT target.book_id FROM chapters target WHERE target.id=$1) \
               AND (CASE WHEN $3::boolean THEN b.lifecycle_status='pending_deletion' \
                         AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id) \
                    ELSE b.visibility='public' AND b.lifecycle_status<>'ordinary_deleted' \
                         AND NOT (b.lifecycle_status='pending_deletion' AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id)) END) \
               AND b.visibility_status='active' AND NOT b.admin_hold \
               AND NOT b.is_deleted AND c.visibility = 'public' AND c.access_level = 'free' \
               AND NOT c.admin_hold AND NOT c.is_deleted \
               AND (c.reader_released_at IS NULL OR c.reader_released_at <= now()) \
               AND c.price_amount=0 \
               AND acl.decision IN ('full_open','full_authenticated','full_restricted')",
        )
        .bind(id)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .bind(pending_only)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_db)?;
        row.map(|row| {
            let chapter = PublicChapterPage {
                version_id: positive_id(row.try_get("version_id").map_err(map_db)?)?,
                book_id: positive_id(row.try_get("book_id").map_err(map_db)?)?,
                book_title: row.try_get("book_title").map_err(map_db)?,
                chapter_title: row.try_get("chapter_title").map_err(map_db)?,
                version_no: row.try_get("version_no").map_err(map_db)?,
                body_markdown: row.try_get("body_markdown").map_err(map_db)?,
                previous_chapter_id: row
                    .try_get::<Option<i64>, _>("previous_chapter_id")
                    .map_err(map_db)?
                    .map(positive_id)
                    .transpose()?,
                next_chapter_id: row
                    .try_get::<Option<i64>, _>("next_chapter_id")
                    .map_err(map_db)?
                    .map(positive_id)
                    .transpose()?,
                next_chapter_is_paid: row.try_get("next_chapter_is_paid").map_err(map_db)?,
                book_completed: row.try_get("book_completed").map_err(map_db)?,
            };
            let requires_same_origin = row.try_get("requires_same_origin").map_err(map_db)?;
            Ok((chapter, requires_same_origin))
        })
        .transpose()
    }
}

#[async_trait]
impl PublicReadingRepository for PgReader {
    async fn public_book(&self, id: u64) -> Result<Option<PublicBookPage>, ReadingError> {
        self.public_book_page(id, 100, None).await
    }

    async fn public_chapter(&self, id: u64) -> Result<Option<PublicChapterPage>, ReadingError> {
        self.public_chapter_for_session(id, None).await
    }
}

mod guest_access;
mod guest_excerpt;
mod toc_window;
pub use guest_access::{CurrentFreeDecision, CurrentFreeText};
