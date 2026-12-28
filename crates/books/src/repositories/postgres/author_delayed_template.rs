//! An account template contains only cadence. It cannot alter a Book or release work.
use super::{book_guest_reading::lock_session, PgAuthoring};
use crate::services::{
    authoring::AuthorError,
    book_delayed_schedule::{parse_publication_times, publication_time_text},
};
use sqlx::{Postgres, Transaction};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorDelayedTemplate {
    pub interval_days: i32,
    pub publication_times: Vec<String>,
    pub revision: i64,
}

fn decode(
    (interval_days, minutes, revision): (i32, Vec<i32>, i64),
) -> Result<AuthorDelayedTemplate, AuthorError> {
    let publication_times = minutes
        .into_iter()
        .map(publication_time_text)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| AuthorError::Unavailable)?;
    parse_publication_times(&publication_times).map_err(|_| AuthorError::Unavailable)?;
    Ok(AuthorDelayedTemplate {
        interval_days,
        publication_times,
        revision,
    })
}

pub(super) async fn select_revision(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    expected_revision: i64,
) -> Result<AuthorDelayedTemplate, AuthorError> {
    if expected_revision < 1 {
        return Err(AuthorError::Invalid);
    }
    let row = sqlx::query_as(
        "SELECT interval_days,publication_times,revision
         FROM author_delayed_publication_templates
         WHERE user_id=$1 AND revision=$2 FOR SHARE",
    )
    .bind(actor)
    .bind(expected_revision)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?
    .ok_or(AuthorError::Conflict)?;
    decode(row)
}

impl PgAuthoring {
    pub async fn author_delayed_publication_template(
        &self,
        actor: i64,
    ) -> Result<Option<AuthorDelayedTemplate>, AuthorError> {
        sqlx::query_as(
            "SELECT t.interval_days,t.publication_times,t.revision
             FROM author_delayed_publication_templates t
             JOIN users u ON u.id=t.user_id AND u.account_state='active'
             WHERE t.user_id=$1 AND t.revision>0",
        )
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .map(decode)
        .transpose()
    }

    pub async fn update_author_delayed_publication_template(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected_revision: i64,
        interval_days: i32,
        publication_times: &[String],
    ) -> Result<i64, AuthorError> {
        if interval_days < 1 || expected_revision < 0 {
            return Err(AuthorError::Invalid);
        }
        let minutes = parse_publication_times(publication_times)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        sqlx::query(
            "INSERT INTO author_delayed_publication_templates(user_id) VALUES($1)
             ON CONFLICT(user_id) DO NOTHING",
        )
        .bind(actor)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let revision = sqlx::query_scalar(
            "UPDATE author_delayed_publication_templates
             SET interval_days=$3,publication_times=$4,revision=revision+1
             WHERE user_id=$1 AND revision=$2 RETURNING revision",
        )
        .bind(actor)
        .bind(expected_revision)
        .bind(interval_days)
        .bind(minutes)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(revision)
    }
}
