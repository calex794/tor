//! B-owned S019/S028/S058 atomic creation, including optional initial settings.
use super::{
    author_delayed_template, book_delayed_schedule, book_guest_reading, book_related,
    legacy_title_guard, owned_book_hash, paid_opening_settings, registration_links,
    ManagedGuestReading, PaidOpeningWrite, PgAuthoring,
};
use crate::{
    repositories::{translation_team_books::PgTeamBooks, translation_teams::TeamError},
    services::{
        authoring::{AuthorError, NewBook},
        book_registration::registration_titles,
    },
};
use sqlx::Row;
use tor_contracts::guest_reading::GuestReadingPolicy;

fn team_error(error: TeamError) -> AuthorError {
    match error {
        TeamError::Invalid => AuthorError::Invalid,
        TeamError::Missing => AuthorError::Missing,
        TeamError::Conflict => AuthorError::Conflict,
        TeamError::Unavailable => AuthorError::Unavailable,
    }
}

impl PgAuthoring {
    /// Creates one private draft requiring site approval. Concurrent retries
    /// with the same payload return the original ID; changed payloads conflict.
    pub async fn create_owned_book(
        &self,
        user_id: i64,
        book: &NewBook,
    ) -> Result<i64, AuthorError> {
        self.create_owned_book_inner(user_id, None, book, None, None, PaidOpeningWrite::Off)
            .await
    }

    /// The initial guest policy is an owner action, bound to the live session.
    /// The same database rollout fence used by existing-book CAS remains active.
    pub async fn create_owned_book_with_session(
        &self,
        user_id: i64,
        digest: &[u8; 32],
        book: &NewBook,
    ) -> Result<i64, AuthorError> {
        self.create_owned_book_inner(
            user_id,
            Some(digest),
            book,
            None,
            None,
            PaidOpeningWrite::Off,
        )
        .await
    }

    /// Pin the reviewed template revision in the command input. The first
    /// successful submission copies its cadence; retries return the saved Book.
    pub async fn create_owned_book_with_schedule_template(
        &self,
        user_id: i64,
        digest: &[u8; 32],
        book: &NewBook,
        template_revision: i64,
        enabled: bool,
    ) -> Result<i64, AuthorError> {
        if template_revision < 1 || book.creation_settings.schedule.is_some() {
            return Err(AuthorError::Invalid);
        }
        self.create_owned_book_inner(
            user_id,
            Some(digest),
            book,
            Some((template_revision, enabled)),
            None,
            PaidOpeningWrite::Off,
        )
        .await
    }

    /// Persist an explicitly selected book override with the one create command.
    /// This does not publish the book or enable paid checkout.
    pub async fn create_owned_book_with_volume_discount(
        &self,
        user_id: i64,
        digest: &[u8; 32],
        book: &NewBook,
        template: Option<(i64, bool)>,
        percent: i16,
    ) -> Result<i64, AuthorError> {
        if !(0..=99).contains(&percent)
            || template.is_some_and(|(revision, _)| {
                revision < 1 || book.creation_settings.schedule.is_some()
            })
        {
            return Err(AuthorError::Invalid);
        }
        self.create_owned_book_inner(
            user_id,
            Some(digest),
            book,
            template,
            Some(percent),
            PaidOpeningWrite::Off,
        )
        .await
    }

    /// The chosen opening policy is persisted with the one create command.
    /// No slot, execution cap or publication is materialized by this operation.
    pub async fn create_owned_book_with_opening_settings(
        &self,
        user_id: i64,
        digest: &[u8; 32],
        book: &NewBook,
        template: Option<(i64, bool)>,
        volume: Option<i16>,
        opening: PaidOpeningWrite,
    ) -> Result<i64, AuthorError> {
        if volume.is_some_and(|percent| !(0..=99).contains(&percent))
            || template.is_some_and(|(revision, _)| {
                revision < 1 || book.creation_settings.schedule.is_some()
            })
        {
            return Err(AuthorError::Invalid);
        }
        opening.validate()?;
        self.create_owned_book_inner(user_id, Some(digest), book, template, volume, opening)
            .await
    }

    async fn create_owned_book_inner(
        &self,
        user_id: i64,
        session_digest: Option<&[u8; 32]>,
        book: &NewBook,
        template: Option<(i64, bool)>,
        volume_override: Option<i16>,
        opening: PaidOpeningWrite,
    ) -> Result<i64, AuthorError> {
        if user_id <= 0 {
            return Err(AuthorError::Forbidden);
        }
        book.creation_settings.validate()?;
        let guest = book.creation_settings.guest_reading;
        if (guest != GuestReadingPolicy::default() || opening != PaidOpeningWrite::Off)
            && session_digest.is_none()
        {
            return Err(AuthorError::Forbidden);
        }
        let digest = owned_book_hash::payload_hash(book);
        let digest = match template {
            Some((revision, enabled)) => {
                owned_book_hash::with_schedule_template(digest, revision, enabled)
            }
            None => digest,
        };
        let digest = match volume_override {
            Some(percent) => owned_book_hash::with_volume_discount(digest, percent),
            None => digest,
        };
        let digest = owned_book_hash::with_paid_opening(digest, opening);
        let title_claims = registration_titles(book)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        // Restricted initial settings require the exact general DB scope.
        // A missing closed fence or a single-book pilot is not sufficient.
        if guest.mode() != "open" && !book_guest_reading::general_scope_in_tx(&mut tx).await? {
            return Err(AuthorError::Forbidden);
        }
        registration_links::lock_identity(&mut tx).await?;
        // Explicit grant revocation and creation serialize on the account row.
        // Active administrators also have implicit permission; lock that role
        // when it is the reason for admission, so demotion cannot race creation.
        let allowed: Option<bool> = sqlx::query_scalar(
            "SELECT can_create_books FROM users
             WHERE id=$1 AND account_state='active' FOR SHARE",
        )
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let allowed = allowed.ok_or(AuthorError::Forbidden)?;
        if let Some(session) = session_digest
            && book_guest_reading::lock_session(&mut tx, session).await? != user_id
        {
            return Err(AuthorError::Forbidden);
        }
        if !allowed {
            let administrator: Option<i64> = sqlx::query_scalar(
                "SELECT user_id FROM account_roles
                 WHERE user_id=$1 AND role='administrator' AND is_active FOR SHARE",
            )
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            if administrator != Some(user_id) {
                return Err(AuthorError::Forbidden);
            }
        }
        let claimed = sqlx::query_scalar::<_, i64>(
            "INSERT INTO book_create_commands (user_id, command_key, payload_hash)
             VALUES ($1, $2, $3)
             ON CONFLICT (user_id, command_key) DO NOTHING
             RETURNING user_id",
        )
        .bind(user_id)
        .bind(&book.command_key)
        .bind(&digest[..])
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if claimed.is_none() {
            let existing = sqlx::query(
                "SELECT payload_hash, book_id FROM book_create_commands
                 WHERE user_id=$1 AND command_key=$2 FOR UPDATE",
            )
            .bind(user_id)
            .bind(&book.command_key)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?
            .ok_or(AuthorError::Unavailable)?;
            let previous_digest: Vec<u8> = existing
                .try_get("payload_hash")
                .map_err(|_| AuthorError::Unavailable)?;
            if previous_digest.as_slice() != digest.as_slice() {
                return Err(AuthorError::Conflict);
            }
            let previous_id: Option<i64> = existing
                .try_get("book_id")
                .map_err(|_| AuthorError::Unavailable)?;
            return previous_id.ok_or(AuthorError::Unavailable);
        }
        let existing_identity: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM books WHERE source_identity=$1 AND NOT is_deleted)",
        )
        .bind(&book.source_identity)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if existing_identity {
            return Err(AuthorError::Conflict);
        }
        let source_claims = registration_links::check(&mut tx, book).await?;
        if legacy_title_guard::exists(&mut tx, &title_claims).await? {
            return Err(AuthorError::Conflict);
        }
        let related = &book.creation_settings.related_book_ids;
        book_related::lock_creation_targets(&mut tx, related).await?;
        let [vk_url, telegram_url, comment] = book.creation_settings.project.values();
        let book_id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO books (source_identity, target_language, title, visibility, visibility_status, registration_requires_review, owner_user_id, author_name, genres, tags, fandoms, description, access_level,
                 original_title, original_language, source_url, release_year, project_status, catalog_section, alt_titles,
                 project_vk_url, project_telegram_url, project_comment, chapter_price_override_minor,
                 batch_discount_override_percent,batch_discount_revision)
             VALUES ($1, $2, $3, 'draft', 'pending_moderation', TRUE, $4, $5, $6, $7, $8, $9, 'basic', $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20,
                     $21::SMALLINT,CASE WHEN $21::SMALLINT IS NULL THEN 0 ELSE 1 END)
             RETURNING id",
        )
        .bind(&book.source_identity)
        .bind(&book.target_language)
        .bind(&book.title)
        .bind(user_id)
        .bind(&book.author_name)
        .bind(&book.genres)
        .bind(&book.tags)
        .bind(&book.fandoms)
        .bind(&book.description)
        .bind(&book.original_title)
        .bind(&book.original_language)
        .bind(&book.source_url)
        .bind(book.release_year)
        .bind(&book.project_status)
        .bind(&book.catalog_section)
        .bind(&book.alt_titles)
        .bind(vk_url)
        .bind(telegram_url)
        .bind(comment)
        .bind(book.creation_settings.chapter_price_override_minor)
        .bind(volume_override)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| match error {
            sqlx::Error::Database(ref db) if db.code().as_deref() == Some("23505") => {
                AuthorError::Conflict
            }
            _ => AuthorError::Unavailable,
        })?;
        registration_links::claim(&mut tx, book_id, &book.target_language, &source_claims).await?;
        for &target_id in related {
            book_related::insert_link(&mut tx, book_id, target_id).await?;
        }
        for normalized in &title_claims {
            let claim = sqlx::query(
                "INSERT INTO book_registration_titles (book_id, target_language, normalized_title)
                 VALUES ($1, $2, $3)",
            )
            .bind(book_id)
            .bind(&book.target_language)
            .bind(normalized)
            .execute(&mut *tx)
            .await;
            match claim {
                Ok(_) => (),
                Err(sqlx::Error::Database(ref db)) if db.code().as_deref() == Some("23505") => {
                    return Err(AuthorError::Conflict);
                }
                Err(_) => return Err(AuthorError::Unavailable),
            }
        }
        if guest != GuestReadingPolicy::default() {
            let session = session_digest.ok_or(AuthorError::Forbidden)?;
            book_guest_reading::write_policy_change(
                &mut tx,
                session,
                user_id,
                book_id,
                ManagedGuestReading {
                    policy: GuestReadingPolicy::default(),
                    revision: 0,
                },
                guest,
            )
            .await?;
        }
        // The new Book and seeded owner row are not visible until commit.
        // Recheck the Team gate here; a stale selection rolls the whole create back.
        if let Some(team_id) = book.creation_settings.team_id {
            PgTeamBooks::attach_in_transaction(&mut tx, user_id, team_id, book_id)
                .await
                .map_err(team_error)?;
        }
        if let Some((revision, enabled)) = template {
            let cadence =
                author_delayed_template::select_revision(&mut tx, user_id, revision).await?;
            book_delayed_schedule::replace_in_transaction(
                &mut tx,
                user_id,
                book_id,
                enabled,
                cadence.interval_days,
                &cadence.publication_times,
            )
            .await?;
        } else if let Some(schedule) = &book.creation_settings.schedule {
            book_delayed_schedule::replace_in_transaction(
                &mut tx,
                user_id,
                book_id,
                schedule.enabled,
                schedule.interval_days,
                &schedule.publication_times,
            )
            .await?;
        }
        paid_opening_settings::insert_creation_settings(&mut tx, user_id, book_id, opening).await?;
        sqlx::query(
            "UPDATE book_create_commands SET book_id=$3 WHERE user_id=$1 AND command_key=$2",
        )
        .bind(user_id)
        .bind(&book.command_key)
        .bind(book_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(book_id)
    }
}
