mod author_delayed_template;
pub use author_delayed_template::AuthorDelayedTemplate;
mod book_access_level;
pub use book_access_level::ManagedBookAccessLevel;
mod book_creation;
mod book_description;
pub use book_description::ManagedBookDescription;
mod book_guest_reading;
pub use book_guest_reading::ManagedGuestReading;
mod book_lifecycle;
pub use book_lifecycle::ManagedBookLifecycle;
mod book_ordinary_deletion;
pub use book_ordinary_deletion::OrdinaryDeletionView;
mod book_related;
pub use book_related::{ManagedRelatedBooks, RelatedBookCard};
mod book_source_links;
mod book_titles;
pub use book_titles::OwnedBookTitles;
pub use project_status::OwnedProjectStatus;
mod project_status;
pub use book_source_links::ManagedBookSourceLinks;
pub mod book_delayed_schedule;
mod book_display_group;
mod book_display_order;
pub use book_display_group::{
    ChapterDisplayGroupCommand, ChapterDisplayGroupPreview, ChapterDisplayRankChange,
    ChapterGroupNumberSelection, ChapterOrderHistoryEntry, NumberedGroupPreview,
    NumberedRankChange,
};
pub use book_display_order::{ChapterDisplayMove, ChapterDisplayMovePreview};
pub(crate) mod chapter_batch_import;
mod chapter_bulk_draft_archive;
mod chapter_bulk_publish;
mod chapter_bulk_schedule;
mod chapter_bulk_schedule_change;
mod chapter_edit;
pub(crate) mod chapter_outbox;
mod chapter_price_defaults;
mod chapter_volume_discount;
mod chapter_withdrawal_preview;
pub use chapter_volume_discount::{AccountVolumeDiscount, BookVolumeDiscount};
mod chapter_publish_free;
mod chapter_published_edit;
mod chapter_release;
mod chapter_schedule;
pub use crate::schemas::ScheduledChapter;
pub use chapter_bulk_draft_archive::{
    ArchivedAuthorDraft, BulkDraftArchiveAction, BulkDraftArchivePreview,
};
pub use chapter_bulk_publish::BulkFreePublishPreview;
pub use chapter_bulk_schedule::{BulkFreeSchedulePreview, BulkScheduleChapter, MAX_BULK_SCHEDULE};
pub use chapter_bulk_schedule_change::{BulkScheduleChange, BulkScheduleChangePreview};
pub use chapter_schedule::DueReleaseOutcome;
pub use chapter_withdrawal_preview::{PublishedWithdrawalImpact, PublishedWithdrawalPreview};
mod legacy_title_guard;
mod mail_aliases;
mod origin_metadata;
pub use origin_metadata::{ManagedOriginMetadata, OriginFields};
mod owned_book_hash;
mod owned_chapter_pages;
mod paid_opening_authorization;
pub use paid_opening_authorization::PaidOpeningAuthorization;
mod paid_opening_due;
pub use paid_opening_due::PreparedPaidOpeningSlot;
mod paid_opening_execution;
pub use paid_opening_execution::PreparedPaidOpeningExecution;
mod paid_opening_pause;
pub use paid_opening_pause::PaidOpeningDraftPause;
mod paid_opening_settings;
pub use paid_opening_settings::{PaidOpeningBookForm, PaidOpeningCadence, PaidOpeningWrite};
mod paid_opening_slots;
pub use paid_opening_slots::PaidOpeningSlotClaim;
mod paid_free_opening;
mod registration_links;
mod registration_resubmit;
mod source_alias_guard;
mod title_suggestions;
use crate::{
    domain::{Book, BookKey, Visibility},
    services::{
        authoring::{
            valid_command_key, AuthorError, ChapterAccess, OwnedBook, OwnedBookCard, SaveChapter,
            SavedChapter,
        },
        CatalogError, PublicBookRepository, MAX_PAGE_SIZE,
    },
};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::{
    postgres::{PgPoolOptions, PgRow},
    PgPool, Row,
};
use std::time::Duration;
mod readiness;
use readiness::{require_latest_migration, REQUIRED_MIGRATION};
#[derive(Clone)]
pub struct PgCatalog {
    pool: PgPool,
}
impl PgCatalog {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
    /// Share one bounded pool with the reader and accounts; no extra connections.
    pub fn pool(&self) -> PgPool {
        self.pool.clone()
    }

    /// Transfer the existing pool when this catalogue is no longer needed.
    pub fn into_pool(self) -> PgPool {
        self.pool
    }

    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        Self::connect_bounded(url, 3).await
    }

    /// Evidence-only constructor; retain SQLx ownership in tor-books.
    /// No normal startup path can select a different connection budget.
    #[doc(hidden)]
    pub async fn connect_flow_pool_ci(url: &str, max: u32) -> Result<Self, sqlx::Error> {
        if url != "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci"
            || std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || std::env::var("GITHUB_EVENT_NAME").as_deref() != Ok("pull_request")
            || std::env::var("GITHUB_REPOSITORY").as_deref() != Ok("calex794/tor")
            || std::env::var("GITHUB_HEAD_REF").as_deref() != Ok("i/tor-home-flow-pool-01")
            || std::env::var("DATABASE_URL").as_deref() != Ok(url)
            || std::env::var("TOR_CI_HOME_RANK_SUSTAINED").as_deref() != Ok("1")
            || std::env::var("TOR_FLOW_OBSERVATIONS_ENABLED").as_deref() != Ok("1")
            || std::env::var("TOR_CI_FLOW_POOL").as_deref() != Ok("split")
            || !matches!(max, 1 | 2)
        {
            return Err(sqlx::Error::Protocol("invalid disposable FLOW pool".into()));
        }
        Self::connect_bounded(url, max).await
    }

    async fn connect_bounded(url: &str, max: u32) -> Result<Self, sqlx::Error> {
        let mut options = PgPoolOptions::new()
            .max_connections(max)
            .acquire_timeout(Duration::from_secs(5));
        // PERF-02g: successful SQLx pool acquisitions emit *numeric* timings
        // only on the disposable GitHub CI database. The normal runtime,
        // maximum pool size, connection timeout and query semantics are intact.
        if std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("TOR_CI_PERF02_POOL_TIMING").as_deref() == Ok("1")
            && url.ends_with("@127.0.0.1:5432/tor_ci")
        {
            options = options.acquire_time_level("trace".parse().expect("valid SQLx log level"));
        }
        let pool = options.connect(url).await?;
        let role: String = sqlx::query_scalar("SELECT current_user")
            .fetch_one(&pool)
            .await?;
        if role != "tor_app" {
            return Err(sqlx::Error::Protocol(
                "TOR runtime requires the tor_app database role".into(),
            ));
        }
        let catalog = Self::new(pool);
        catalog.probe().await?;
        Ok(catalog)
    }
    pub async fn close_for_test(&self) {
        self.pool.close().await;
    }
    /// Unavailable schema, missing migration, and broken PG return 503 through web.
    pub async fn probe(&self) -> Result<(), sqlx::Error> {
        let applied: Option<i64> = sqlx::query_scalar(
            "SELECT version FROM _sqlx_migrations WHERE version=$1 AND success=TRUE",
        )
        .bind(REQUIRED_MIGRATION)
        .fetch_optional(&self.pool)
        .await?;
        require_latest_migration(applied)?;
        sqlx::query(
            "SELECT id, source_identity, target_language, title, visibility \
             FROM books WHERE visibility='public' AND visibility_status='active' AND NOT admin_hold \
             AND NOT is_deleted LIMIT 0",
        )
        .execute(&self.pool)
        .await?;
        // Readiness must cover working drafts, not just the public catalog schema.
        sqlx::query("SELECT chapter_id, version_id FROM chapter_working_drafts LIMIT 0")
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
fn decode_public(row: PgRow) -> Result<Book, CatalogError> {
    let id: i64 = row.try_get("id").map_err(|_| CatalogError::Unavailable)?;
    let identity: String = row
        .try_get("source_identity")
        .map_err(|_| CatalogError::Unavailable)?;
    let language: String = row
        .try_get("target_language")
        .map_err(|_| CatalogError::Unavailable)?;
    let title: String = row
        .try_get("title")
        .map_err(|_| CatalogError::Unavailable)?;
    let visibility: String = row
        .try_get("visibility")
        .map_err(|_| CatalogError::Unavailable)?;
    if visibility != "public" {
        return Err(CatalogError::Unavailable);
    }
    let id = u64::try_from(id).map_err(|_| CatalogError::Unavailable)?;
    let key = BookKey::new(identity, language).map_err(|_| CatalogError::Unavailable)?;
    Book::new(id, key, title, Visibility::Public).map_err(|_| CatalogError::Unavailable)
}
#[async_trait]
impl PublicBookRepository for PgCatalog {
    async fn list_public(&self, limit: usize) -> Result<Vec<Book>, CatalogError> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit) {
            return Err(CatalogError::InvalidLimit);
        }
        let limit = i64::try_from(limit).map_err(|_| CatalogError::InvalidLimit)?;
        let rows = sqlx::query(
            "SELECT id,source_identity,target_language,title,visibility \
             FROM books WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND NOT admin_hold AND NOT is_deleted \
             ORDER BY id ASC LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| CatalogError::Unavailable)?;
        rows.into_iter().map(decode_public).collect()
    }
    async fn get_public(&self, id: u64) -> Result<Option<Book>, CatalogError> {
        let id = match i64::try_from(id) {
            Ok(n) if n > 0 => n,
            _ => return Ok(None),
        };
        sqlx::query(
            "SELECT id,source_identity,target_language,title,visibility \
             FROM books WHERE id=$1 AND visibility='public' AND visibility_status='active' AND access_level='basic' AND NOT admin_hold AND NOT is_deleted",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| CatalogError::Unavailable)?
        .map(decode_public)
        .transpose()
    }
}

/// Author-side PostgreSQL operations. Public catalog reads remain separate.
#[derive(Clone)]
pub struct PgAuthoring {
    pool: PgPool,
}

impl PgAuthoring {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
    /// Read only this author's books, with a bounded amount of HTML data.
    pub async fn list_owned_books(&self, user_id: i64) -> Result<Vec<OwnedBookCard>, AuthorError> {
        if user_id <= 0 {
            return Err(AuthorError::Forbidden);
        }
        let rows = sqlx::query(
            "SELECT b.id,b.title,b.visibility,b.visibility_status,
                    b.lifecycle_status='pending_deletion' AS awaiting_deletion,
                    c.chapter_no AS last_chapter_no
             FROM (
                 SELECT id,title,visibility,visibility_status,lifecycle_status FROM books
                 WHERE owner_user_id=$1 AND NOT is_deleted AND NOT admin_hold
                 ORDER BY id DESC LIMIT 100
             ) b
             LEFT JOIN LATERAL (
                 SELECT chapter_no FROM chapters
                 WHERE book_id=b.id AND NOT is_deleted AND NOT admin_hold
                 ORDER BY chapter_no DESC LIMIT 1
             ) c ON true
             ORDER BY b.id DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        rows.into_iter()
            .map(|row| {
                Ok(OwnedBookCard {
                    id: row.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                    title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                    visibility: row
                        .try_get("visibility")
                        .map_err(|_| AuthorError::Unavailable)?,
                    visibility_status: row
                        .try_get("visibility_status")
                        .map_err(|_| AuthorError::Unavailable)?,
                    awaiting_deletion: row
                        .try_get("awaiting_deletion")
                        .map_err(|_| AuthorError::Unavailable)?,
                    last_chapter_no: row
                        .try_get("last_chapter_no")
                        .map_err(|_| AuthorError::Unavailable)?,
                })
            })
            .collect()
    }

    /// Owner-scoped publication status. Guests must never infer private drafts.
    pub async fn owned_book_is_public(
        &self,
        user_id: i64,
        book_id: i64,
    ) -> Result<bool, AuthorError> {
        if user_id <= 0 || book_id <= 0 {
            return Err(AuthorError::Missing);
        }
        let status: Option<String> = sqlx::query_scalar(
            "SELECT visibility FROM books
             WHERE id=$1 AND owner_user_id=$2 AND NOT is_deleted AND NOT admin_hold",
        )
        .bind(book_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        match status.as_deref() {
            Some("public") => Ok(true),
            Some("draft") => Ok(false),
            Some(_) => Err(AuthorError::Unavailable),
            None => Err(AuthorError::Missing),
        }
    }

    /// Legacy internal callers retain the historical 200-row bound.
    pub async fn list_owned_chapters(
        &self,
        user_id: i64,
        book_id: i64,
    ) -> Result<Vec<crate::services::authoring::OwnedChapterSummary>, AuthorError> {
        let page = self
            .list_owned_chapters_page_with_limit(user_id, book_id, None, 200)
            .await?;
        Ok(page.chapters)
    }

    /// Never reveal an unpublished book, including its existence, to a non-owner.
    pub async fn owned_book(
        &self,
        user_id: i64,
        book_id: i64,
    ) -> Result<Option<OwnedBook>, AuthorError> {
        if user_id <= 0 || book_id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT id, title FROM books
             WHERE id=$1 AND owner_user_id=$2 AND NOT is_deleted AND NOT admin_hold",
        )
        .bind(book_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        row.map(|row| {
            Ok(OwnedBook {
                id: row.try_get("id").map_err(|_| AuthorError::Unavailable)?,
                title: row.try_get("title").map_err(|_| AuthorError::Unavailable)?,
            })
        })
        .transpose()
    }
}

/// First real writer vertical: create immutable, free chapter version and
/// publication pointer in one PostgreSQL transaction. Never expose paid text.
impl PgAuthoring {
    pub async fn create_free_chapter(
        &self,
        actor: i64,
        request: &SaveChapter,
    ) -> Result<SavedChapter, AuthorError> {
        if actor <= 0
            || request.book_id <= 0
            || request.chapter_id.is_some()
            || request.expected_revision != 0
            || request.number < 0
            || request.access != ChapterAccess::Free
            || request.price_amount != 0
            || !valid_command_key(&request.command_key)
            || request.title.chars().count() == 0
            || request.title.chars().count() > 200
            || request.body.chars().count() == 0
            || request.body.chars().count() > 50_000
        {
            return Err(AuthorError::Invalid);
        }
        let mut hasher = Sha256::new();
        for value in [
            request.book_id.to_string(),
            request.number.to_string(),
            request.title.clone(),
            request.body.clone(),
            request.access.as_str().to_owned(),
            request.price_amount.to_string(),
        ] {
            hasher.update((value.len() as u64).to_be_bytes());
            hasher.update(value.as_bytes());
        }
        let digest: [u8; 32] = hasher.finalize().into();
        let content_sha256: [u8; 32] = Sha256::digest(request.body.as_bytes()).into();
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        // Book row lock serializes owner changes and competing chapter saves.
        let book_visibility: Option<String> = sqlx::query_scalar(
            "SELECT visibility FROM books
             WHERE id=$1 AND owner_user_id=$2 AND NOT admin_hold AND NOT is_deleted
             FOR UPDATE",
        )
        .bind(request.book_id)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let book_visibility = book_visibility.ok_or(AuthorError::Missing)?;
        // Public-book chapters use a separate release command.
        if book_visibility != "draft" {
            return Err(AuthorError::Conflict);
        }

        let claimed: Option<i64> = sqlx::query_scalar(
            "INSERT INTO chapter_save_commands (user_id, command_key, payload_hash)
             VALUES ($1,$2,$3) ON CONFLICT (user_id,command_key) DO NOTHING
             RETURNING user_id",
        )
        .bind(actor)
        .bind(&request.command_key)
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if claimed.is_none() {
            let row = sqlx::query(
                "SELECT payload_hash, chapter_id, version_id, saved_revision
                 FROM chapter_save_commands WHERE user_id=$1 AND command_key=$2 FOR UPDATE",
            )
            .bind(actor)
            .bind(&request.command_key)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            let prior: Vec<u8> = row
                .try_get("payload_hash")
                .map_err(|_| AuthorError::Unavailable)?;
            if prior.as_slice() != digest.as_slice() {
                return Err(AuthorError::Conflict);
            }
            return Ok(SavedChapter {
                chapter_id: row
                    .try_get::<Option<i64>, _>("chapter_id")
                    .map_err(|_| AuthorError::Unavailable)?
                    .ok_or(AuthorError::Unavailable)?,
                version_id: row
                    .try_get::<Option<i64>, _>("version_id")
                    .map_err(|_| AuthorError::Unavailable)?
                    .ok_or(AuthorError::Unavailable)?,
                revision: row
                    .try_get::<Option<i64>, _>("saved_revision")
                    .map_err(|_| AuthorError::Unavailable)?
                    .ok_or(AuthorError::Unavailable)?,
            });
        }

        let number =
            super::chapter_number::assign(&mut tx, request.book_id, request.number).await?;
        let chapter_id: i64 = sqlx::query_scalar(
            "INSERT INTO chapters (book_id,chapter_no,title,visibility,access_level,price_amount,edit_revision)
             VALUES ($1,$2,$3,'public','free',0,1) RETURNING id",
        )
        .bind(request.book_id)
        .bind(number)
        .bind(&request.title)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| match error {
            sqlx::Error::Database(ref db) if db.code().as_deref() == Some("23505") =>
                AuthorError::Conflict,
            _ => AuthorError::Unavailable,
        })?;
        let version_id: i64 = sqlx::query_scalar(
            "INSERT INTO chapter_versions (chapter_id,version_no,body_markdown,content_sha256)
             VALUES ($1,1,$2,$3) RETURNING id",
        )
        .bind(chapter_id)
        .bind(&request.body)
        .bind(content_sha256.as_slice())
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query("INSERT INTO chapter_publications(chapter_id,version_id) VALUES ($1,$2)")
            .bind(chapter_id)
            .bind(version_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;

        // No release event on save. release_book emits it atomically when
        // the owner deliberately makes the previously hidden book public.
        sqlx::query(
            "UPDATE chapter_save_commands
             SET chapter_id=$3,version_id=$4,saved_revision=1
             WHERE user_id=$1 AND command_key=$2",
        )
        .bind(actor)
        .bind(&request.command_key)
        .bind(chapter_id)
        .bind(version_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(SavedChapter {
            chapter_id,
            version_id,
            revision: 1,
        })
    }

    /// Release is a deliberate owner action, not a side effect of editing.
    /// It refuses books without at least one visible free published chapter.
    pub async fn release_book(&self, actor: i64, book_id: i64) -> Result<(), AuthorError> {
        if actor <= 0 || book_id <= 0 {
            return Err(AuthorError::Missing);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let book_id: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM books WHERE id=$1 AND owner_user_id=$2
             AND NOT admin_hold AND NOT is_deleted FOR UPDATE",
        )
        .bind(book_id)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let book_id = book_id.ok_or(AuthorError::Missing)?;
        let can_release: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM chapters c
                JOIN chapter_publications p ON p.chapter_id=c.id
                WHERE c.book_id=$1 AND c.visibility='public' AND c.access_level='free'
                  AND NOT c.admin_hold AND NOT c.is_deleted
                  AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             )",
        )
        .bind(book_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if !can_release {
            return Err(AuthorError::Conflict);
        }
        sqlx::query("UPDATE books SET visibility='public' WHERE id=$1")
            .bind(book_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        chapter_outbox::enqueue_book_first_releases(&mut tx, book_id, actor).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)
    }
}
