//! Configuration snapshots for native forms, not execution authorizations.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningBookForm {
    pub ownership_revision: i64,
    pub revision: i64,
    pub selection: PaidOpeningWrite,
    pub inherited: Option<PaidOpeningCadence>,
}

const ACCOUNT_QUERY: &str =
    "SELECT revision,enabled,chapters_per_slot,interval_days,moscow_minute,configured_cap
     FROM author_paid_opening_defaults WHERE user_id=$1 FOR SHARE";

fn account_form(
    row: Option<sqlx::postgres::PgRow>,
) -> Result<Option<(i64, PaidOpeningCadence)>, AuthorError> {
    row.map(|row| {
        let cadence = PaidOpeningCadence::from_row(&row)?;
        cadence
            .configuration()
            .map_err(|_| AuthorError::Unavailable)?;
        Ok((
            row.try_get("revision")
                .map_err(|_| AuthorError::Unavailable)?,
            cadence,
        ))
    })
    .transpose()
}

impl PgAuthoring {
    /// Called only from the authenticated account settings page.
    pub async fn author_paid_opening_form(
        &self,
        actor: i64,
    ) -> Result<Option<(i64, PaidOpeningCadence)>, AuthorError> {
        account_form(
            sqlx::query(ACCOUNT_QUERY)
                .bind(actor)
                .fetch_optional(&self.pool)
                .await
                .map_err(|_| AuthorError::Unavailable)?,
        )
    }

    pub async fn owned_paid_opening_form(
        &self,
        digest: &[u8; 32],
        book: i64,
    ) -> Result<PaidOpeningBookForm, AuthorError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let actor = lock_session(&mut tx, digest).await?;
        let ownership_revision = lock_owned_book(&mut tx, book, actor).await?;
        let row = sqlx::query(
            "SELECT owner_user_id,ownership_revision,revision,mode,cadence_enabled AS enabled,
                    chapters_per_slot,interval_days,moscow_minute,configured_cap
             FROM book_paid_opening_settings WHERE book_id=$1",
        )
        .bind(book)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let mut view = PaidOpeningBookForm {
            ownership_revision,
            revision: 0,
            selection: PaidOpeningWrite::Off,
            inherited: None,
        };
        if let Some(row) = row {
            view.revision = row
                .try_get("revision")
                .map_err(|_| AuthorError::Unavailable)?;
            let previous_owner: i64 = row
                .try_get("owner_user_id")
                .map_err(|_| AuthorError::Unavailable)?;
            let previous_ownership: i64 = row
                .try_get("ownership_revision")
                .map_err(|_| AuthorError::Unavailable)?;
            // Preserve CAS on an old row, but never display the old owner's
            // configuration as current (including A -> B -> A).
            if previous_owner == actor && previous_ownership == ownership_revision {
                view.selection = match row.try_get("mode").map_err(|_| AuthorError::Unavailable)? {
                    "off" => PaidOpeningWrite::Off,
                    "inherit" => PaidOpeningWrite::Inherit,
                    "override" => {
                        let cadence = PaidOpeningCadence::from_row(&row)?;
                        cadence
                            .configuration()
                            .map_err(|_| AuthorError::Unavailable)?;
                        PaidOpeningWrite::Override(cadence)
                    }
                    _ => return Err(AuthorError::Unavailable),
                };
            }
        }
        if view.selection == PaidOpeningWrite::Inherit {
            view.inherited = account_form(
                sqlx::query(ACCOUNT_QUERY)
                    .bind(actor)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(|_| AuthorError::Unavailable)?,
            )?
            .map(|(_, cadence)| cadence);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(view)
    }
}
