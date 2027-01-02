//! Owner-only revisioned settings. No slots, caps, or chapters are changed.
use super::{book_guest_reading::lock_session, PgAuthoring};
use crate::services::{
    authoring::AuthorError,
    book_delayed_schedule::publication_time_text,
    paid_free_opening::{OpeningCap, PaidOpeningPolicy},
    paid_opening_selection::{
        BookPaidOpeningMode, EffectivePaidOpening, PaidOpeningAccountDefault,
        PaidOpeningBookSelection, PaidOpeningConfiguration,
    },
};
use sqlx::{Postgres, Row, Transaction};
mod bulk;
mod form_view;
pub use bulk::{OwnedOpeningBatch, OwnedOpeningRow, MAX_OWNER_OPENING_BATCH};
pub use form_view::PaidOpeningBookForm;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningCadence {
    pub enabled: bool,
    pub chapters_per_slot: i32,
    pub interval_days: i32,
    pub moscow_minute: i32,
    pub configured_cap: i32,
}

impl PaidOpeningCadence {
    fn configuration(self) -> Result<PaidOpeningConfiguration, AuthorError> {
        Ok(PaidOpeningConfiguration {
            policy: PaidOpeningPolicy::new(
                self.enabled,
                self.chapters_per_slot,
                self.interval_days,
                &publication_time_text(self.moscow_minute)?,
            )?,
            configured_cap: OpeningCap::from_setting(self.configured_cap)?,
        })
    }

    fn from_row(row: &sqlx::postgres::PgRow) -> Result<Self, AuthorError> {
        (|| {
            Ok::<_, sqlx::Error>(Self {
                enabled: row.try_get("enabled")?,
                chapters_per_slot: row.try_get("chapters_per_slot")?,
                interval_days: row.try_get("interval_days")?,
                moscow_minute: row.try_get("moscow_minute")?,
                configured_cap: row.try_get("configured_cap")?,
            })
        })()
        .map_err(|_| AuthorError::Unavailable)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidOpeningWrite {
    Off,
    Inherit,
    Override(PaidOpeningCadence),
}

impl PaidOpeningWrite {
    pub fn validate(self) -> Result<(), AuthorError> {
        if let Self::Override(cadence) = self {
            cadence.configuration()?;
        }
        Ok(())
    }
}

/// The Book was inserted in the caller's live-session creation transaction.
/// A new Book starts at ownership epoch 1. No execution state is seeded.
pub(super) async fn insert_creation_settings(
    tx: &mut Transaction<'_, Postgres>,
    owner: i64,
    book: i64,
    opening: PaidOpeningWrite,
) -> Result<(), AuthorError> {
    let (mode, custom) = match opening {
        PaidOpeningWrite::Off => return Ok(()),
        PaidOpeningWrite::Inherit => ("inherit", None),
        PaidOpeningWrite::Override(cadence) => {
            cadence.configuration()?;
            ("override", Some(cadence))
        }
    };
    let ownership = lock_owned_book(tx, book, owner).await?;
    sqlx::query(
        "INSERT INTO book_paid_opening_settings
             (book_id,owner_user_id,ownership_revision,revision,mode,cadence_enabled,
              chapters_per_slot,interval_days,moscow_minute,configured_cap)
         VALUES($1,$2,$3,1,$4,$5,$6,$7,$8,$9)",
    )
    .bind(book)
    .bind(owner)
    .bind(ownership)
    .bind(mode)
    .bind(custom.map(|c| c.enabled))
    .bind(custom.map(|c| c.chapters_per_slot))
    .bind(custom.map(|c| c.interval_days))
    .bind(custom.map(|c| c.moscow_minute))
    .bind(custom.map(|c| c.configured_cap))
    .execute(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(())
}

pub(super) async fn lock_owned_book(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    actor: i64,
) -> Result<i64, AuthorError> {
    let owned: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM books WHERE id=$1 AND owner_user_id=$2
           AND NOT admin_hold AND NOT is_deleted
           AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted') FOR UPDATE",
    )
    .bind(book)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if owned.is_none() {
        return Err(AuthorError::Missing);
    }
    sqlx::query_scalar(
        "SELECT COALESCE(MAX(id)+1,1) FROM book_owner_transfer_events WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)
}

impl PgAuthoring {
    pub async fn save_paid_opening_account_default(
        &self,
        digest: &[u8; 32],
        expected_revision: i64,
        cadence: PaidOpeningCadence,
    ) -> Result<i64, AuthorError> {
        if !(0..i64::MAX).contains(&expected_revision) {
            return Err(AuthorError::Invalid);
        }
        cadence.configuration()?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let actor = lock_session(&mut tx, digest).await?;
        let revision = sqlx::query_scalar(
            "INSERT INTO author_paid_opening_defaults
                 (user_id,revision,enabled,chapters_per_slot,interval_days,moscow_minute,configured_cap)
             SELECT $1,$2::bigint+1,$3,$4,$5,$6,$7
             WHERE $2=0 OR EXISTS (
                 SELECT 1 FROM author_paid_opening_defaults WHERE user_id=$1 AND revision=$2
             )
             ON CONFLICT(user_id) DO UPDATE SET revision=EXCLUDED.revision,enabled=EXCLUDED.enabled,
                 chapters_per_slot=EXCLUDED.chapters_per_slot,interval_days=EXCLUDED.interval_days,
                 moscow_minute=EXCLUDED.moscow_minute,configured_cap=EXCLUDED.configured_cap
             WHERE author_paid_opening_defaults.revision=$2 RETURNING revision",
        )
        .bind(actor)
        .bind(expected_revision)
        .bind(cadence.enabled)
        .bind(cadence.chapters_per_slot)
        .bind(cadence.interval_days)
        .bind(cadence.moscow_minute)
        .bind(cadence.configured_cap)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(revision)
    }

    pub async fn save_paid_opening_book_settings(
        &self,
        digest: &[u8; 32],
        book: i64,
        expected: (i64, i64),
        mode: PaidOpeningWrite,
    ) -> Result<i64, AuthorError> {
        self.save_book_opening_checked(digest, book, expected, mode, None)
            .await
    }

    /// The batch confirmation additionally binds the actor and, for inheritance,
    /// the exact author template revision shown in the server-side review.
    pub async fn apply_reviewed_paid_opening(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        expected: (i64, i64),
        mode: PaidOpeningWrite,
        account_revision: Option<i64>,
    ) -> Result<i64, AuthorError> {
        if actor <= 0
            || (mode == PaidOpeningWrite::Inherit) != account_revision.is_some()
            || account_revision.is_some_and(|revision| revision <= 0)
        {
            return Err(AuthorError::Invalid);
        }
        self.save_book_opening_checked(
            digest,
            book,
            expected,
            mode,
            Some((actor, account_revision)),
        )
        .await
    }

    async fn save_book_opening_checked(
        &self,
        digest: &[u8; 32],
        book: i64,
        (expected_ownership, expected_revision): (i64, i64),
        mode: PaidOpeningWrite,
        reviewed: Option<(i64, Option<i64>)>,
    ) -> Result<i64, AuthorError> {
        if book <= 0 || expected_ownership <= 0 || !(0..i64::MAX).contains(&expected_revision) {
            return Err(AuthorError::Invalid);
        }
        let (mode, custom) = match mode {
            PaidOpeningWrite::Off => ("off", None),
            PaidOpeningWrite::Inherit => ("inherit", None),
            PaidOpeningWrite::Override(cadence) => {
                cadence.configuration()?;
                ("override", Some(cadence))
            }
        };
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let actor = lock_session(&mut tx, digest).await?;
        if let Some((expected_actor, _)) = reviewed {
            if actor != expected_actor {
                return Err(AuthorError::Forbidden);
            }
            super::chapter_price_defaults::lock_book_owner(&mut tx, actor, book).await?;
        }
        let ownership = lock_owned_book(&mut tx, book, actor).await?;
        if ownership != expected_ownership {
            return Err(AuthorError::Conflict);
        }
        if let Some((_, Some(expected_account_revision))) = reviewed {
            let current: Option<i64> = sqlx::query_scalar(
                "SELECT revision FROM author_paid_opening_defaults WHERE user_id=$1 FOR SHARE",
            )
            .bind(actor)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            if current != Some(expected_account_revision) {
                return Err(AuthorError::Conflict);
            }
        }
        let revision = sqlx::query_scalar(
            "INSERT INTO book_paid_opening_settings
                 (book_id,owner_user_id,ownership_revision,revision,mode,cadence_enabled,
                  chapters_per_slot,interval_days,moscow_minute,configured_cap)
             SELECT $1,$2,$3,$4::bigint+1,$5,$6,$7,$8,$9,$10
             WHERE $4=0 OR EXISTS (
                 SELECT 1 FROM book_paid_opening_settings WHERE book_id=$1 AND revision=$4
             )
             ON CONFLICT(book_id) DO UPDATE SET owner_user_id=EXCLUDED.owner_user_id,
                 ownership_revision=EXCLUDED.ownership_revision,revision=EXCLUDED.revision,
                 mode=EXCLUDED.mode,cadence_enabled=EXCLUDED.cadence_enabled,
                 chapters_per_slot=EXCLUDED.chapters_per_slot,interval_days=EXCLUDED.interval_days,
                 moscow_minute=EXCLUDED.moscow_minute,configured_cap=EXCLUDED.configured_cap
             WHERE book_paid_opening_settings.revision=$4 RETURNING revision",
        )
        .bind(book)
        .bind(actor)
        .bind(ownership)
        .bind(expected_revision)
        .bind(mode)
        .bind(custom.map(|c| c.enabled))
        .bind(custom.map(|c| c.chapters_per_slot))
        .bind(custom.map(|c| c.interval_days))
        .bind(custom.map(|c| c.moscow_minute))
        .bind(custom.map(|c| c.configured_cap))
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(revision)
    }

    pub async fn owned_paid_opening_settings(
        &self,
        digest: &[u8; 32],
        book: i64,
    ) -> Result<Option<EffectivePaidOpening>, AuthorError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let actor = lock_session(&mut tx, digest).await?;
        let ownership = lock_owned_book(&mut tx, book, actor).await?;
        let selected = resolve_locked_selection(&mut tx, book, actor, ownership).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(selected)
    }

    /// Finalization-side policy fence. Call inside the same short PostgreSQL
    /// transaction that uses this permission, after object I/O. Keeping the
    /// transaction open holds Book and, for inheritance only, the default row.
    /// This does not claim a slot, enable work, or create an execution cap.
    pub async fn lock_current_paid_opening_settings(
        tx: &mut Transaction<'_, Postgres>,
        book: i64,
        owner: i64,
        expected: EffectivePaidOpening,
    ) -> Result<(), AuthorError> {
        let ownership = lock_owned_book(tx, book, owner).await?;
        let active: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
        )
        .bind(owner)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if active.is_none() {
            return Err(AuthorError::Conflict);
        }
        let live = resolve_locked_selection(tx, book, owner, ownership)
            .await?
            .ok_or(AuthorError::Conflict)?;
        if live.budget(0, OpeningCap::Unlimited) == 0 {
            return Err(AuthorError::Conflict);
        }
        expected.require_current(live)
    }
}

/// Book already locked. An inherited snapshot is usable until this
/// transaction commits or rolls back, not after returning from it.
pub(super) async fn resolve_locked_selection(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    actor: i64,
    ownership: i64,
) -> Result<Option<EffectivePaidOpening>, AuthorError> {
    let row = sqlx::query(
        "SELECT owner_user_id,ownership_revision,revision,mode,cadence_enabled AS enabled,
                chapters_per_slot,interval_days,moscow_minute,configured_cap
         FROM book_paid_opening_settings WHERE book_id=$1",
    )
    .bind(book)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let owner: i64 = row
        .try_get("owner_user_id")
        .map_err(|_| AuthorError::Unavailable)?;
    let revision: i64 = row
        .try_get("revision")
        .map_err(|_| AuthorError::Unavailable)?;
    let epoch: i64 = row
        .try_get("ownership_revision")
        .map_err(|_| AuthorError::Unavailable)?;
    let mode = if owner != actor || epoch != ownership {
        BookPaidOpeningMode::Off
    } else {
        match row.try_get("mode").map_err(|_| AuthorError::Unavailable)? {
            "off" => BookPaidOpeningMode::Off,
            "inherit" => BookPaidOpeningMode::Inherit,
            "override" => BookPaidOpeningMode::Override(
                PaidOpeningCadence::from_row(&row)?
                    .configuration()
                    .map_err(|_| AuthorError::Unavailable)?,
            ),
            _ => return Err(AuthorError::Unavailable),
        }
    };
    let account =
        if mode == BookPaidOpeningMode::Inherit {
            sqlx::query(
            "SELECT revision,enabled,chapters_per_slot,interval_days,moscow_minute,configured_cap
             FROM author_paid_opening_defaults WHERE user_id=$1 FOR SHARE",
        )
        .bind(actor)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .map(|row| {
            Ok::<_, AuthorError>(PaidOpeningAccountDefault {
                owner_id: actor,
                revision: row.try_get("revision").map_err(|_| AuthorError::Unavailable)?,
                configuration: PaidOpeningCadence::from_row(&row)?
                    .configuration()
                    .map_err(|_| AuthorError::Unavailable)?,
            })
        })
        .transpose()?
        } else {
            None
        };
    let selected = PaidOpeningBookSelection {
        book_id: book,
        owner_id: actor,
        ownership_revision: ownership,
        selection_revision: revision,
        mode,
    }
    .effective(account)?;
    Ok(Some(selected))
}
