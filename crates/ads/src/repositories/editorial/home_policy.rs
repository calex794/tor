//! Append-only home policy repository. Each row is also the command receipt.
use super::{limits, PgEditorial};
use crate::{
    domain::{
        editorial::{valid_command_key, Administrator, EditorialError},
        home_policy::{HomePolicy, HomePolicyChange, HomePolicyCommand, HomePolicyRevision},
    },
    services::home_policy::{HomePolicyPage, HomePolicyStore, HISTORY_PAGE_SIZE},
};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::{postgres::PgRow, Postgres, Row, Transaction};

fn number(row: &PgRow, column: &str) -> Result<u32, EditorialError> {
    u32::try_from(row.try_get::<i32, _>(column)?).map_err(|_| EditorialError::Unavailable)
}

fn decode(row: PgRow) -> Result<HomePolicyRevision, EditorialError> {
    let policy = HomePolicy::new(
        number(&row, "slots")?,
        number(&row, "editorial_limit")?,
        number(&row, "personalization_percent")?,
        number(&row, "owner_percent")?,
        number(&row, "minimum_organic_slots")?,
    )
    .map_err(|_| EditorialError::Unavailable)?;
    Ok(HomePolicyRevision {
        revision: row.try_get("revision")?,
        previous_revision: row.try_get("previous_revision")?,
        restored_from: row.try_get("restored_from")?,
        actor_id: row.try_get("actor_id")?,
        created_at: row.try_get("created_at_text")?,
        policy,
    })
}

async fn by_revision(
    tx: &mut Transaction<'_, Postgres>,
    revision: i64,
) -> Result<HomePolicyRevision, EditorialError> {
    sqlx::query(
        "SELECT *,created_at::text AS created_at_text FROM home_policy_revisions WHERE revision=$1",
    )
    .bind(revision)
    .fetch_optional(&mut **tx)
    .await?
    .map(decode)
    .transpose()?
    .ok_or(EditorialError::NotFound)
}

async fn receipt(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    key: &[u8],
    command: HomePolicyCommand,
    policy: HomePolicy,
    restored_from: Option<i64>,
) -> Result<Option<HomePolicyRevision>, EditorialError> {
    let row = sqlx::query(
        "SELECT *,created_at::text AS created_at_text FROM home_policy_revisions
         WHERE actor_id=$1 AND command_key=$2",
    )
    .bind(actor)
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let saved = decode(row)?;
    if saved.previous_revision != Some(command.expected_revision)
        || saved.policy != policy
        || saved.restored_from != restored_from
    {
        return Err(EditorialError::Conflict);
    }
    Ok(Some(saved))
}

fn db_int(value: u32) -> Result<i32, EditorialError> {
    i32::try_from(value).map_err(|_| EditorialError::Invalid)
}

#[async_trait]
impl HomePolicyStore for PgEditorial {
    async fn current_home_policy(&self) -> Result<HomePolicyRevision, EditorialError> {
        // The live HTTP deadline is not a server-side lock cancellation.
        // Set tight database limits so repeated requests cannot park pool slots.
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "SELECT set_config('lock_timeout','25ms',true),
                    set_config('statement_timeout','35ms',true)",
        )
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query(
            "SELECT *,created_at::text AS created_at_text FROM home_policy_revisions
             ORDER BY revision DESC LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(EditorialError::Unavailable)?;
        tx.commit().await?;
        decode(row)
    }

    async fn home_policy_page(
        &self,
        before: Option<i64>,
    ) -> Result<HomePolicyPage, EditorialError> {
        if before.is_some_and(|revision| revision <= 0) {
            return Err(EditorialError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, true).await?;
        let current = sqlx::query(
            "SELECT *,created_at::text AS created_at_text FROM home_policy_revisions
             ORDER BY revision DESC LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(decode)
        .transpose()?
        .ok_or(EditorialError::Unavailable)?;
        let mut history = sqlx::query(
            "SELECT *,created_at::text AS created_at_text FROM home_policy_revisions
             WHERE revision<$1 ORDER BY revision DESC LIMIT $2",
        )
        .bind(before.unwrap_or(current.revision).min(current.revision))
        .bind(i64::try_from(HISTORY_PAGE_SIZE + 1).map_err(|_| EditorialError::Unavailable)?)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(decode)
        .collect::<Result<Vec<_>, _>>()?;
        tx.commit().await?;
        let next_before = if history.len() > HISTORY_PAGE_SIZE {
            history.truncate(HISTORY_PAGE_SIZE);
            history.last().map(|row| row.revision)
        } else {
            None
        };
        Ok(HomePolicyPage {
            current,
            history,
            next_before,
        })
    }

    async fn change_home_policy(
        &self,
        admin: &Administrator,
        key: &str,
        command: HomePolicyCommand,
    ) -> Result<HomePolicyRevision, EditorialError> {
        if admin.user_id <= 0 || !valid_command_key(key) || !command.valid() {
            return Err(EditorialError::Invalid);
        }
        let key_hash: [u8; 32] = Sha256::digest(key.as_bytes()).into();
        let mut tx = self.pool.begin().await?;
        limits(&mut tx, false).await?;
        sqlx::query("SELECT set_config('tor.editorial_session',encode($1::bytea,'hex'),true)")
            .bind(admin.session_digest.as_slice())
            .execute(&mut *tx)
            .await?;
        let actor: i64 = sqlx::query_scalar("SELECT public.editorial_administrator()")
            .fetch_one(&mut *tx)
            .await?;
        if actor != admin.user_id {
            return Err(EditorialError::Denied);
        }
        let (policy, restored_from) = match command.change {
            HomePolicyChange::Replace(policy) => (policy, None),
            HomePolicyChange::Restore { revision } => {
                (by_revision(&mut tx, revision).await?.policy, Some(revision))
            }
        };
        if let Some(saved) =
            receipt(&mut tx, actor, &key_hash, command, policy, restored_from).await?
        {
            tx.commit().await?;
            return Ok(saved);
        }
        // The successor PK and immutable predecessor FK implement CAS. The
        // loser of a concurrent insert can only replay its own exact receipt.
        let current: i64 = sqlx::query_scalar(
            "SELECT revision FROM home_policy_revisions ORDER BY revision DESC LIMIT 1",
        )
        .fetch_one(&mut *tx)
        .await?;
        let inserted = if current == command.expected_revision {
            sqlx::query(
                "INSERT INTO home_policy_revisions
                 (revision,previous_revision,restored_from,actor_id,command_key,slots,
                  editorial_limit,personalization_percent,owner_percent,minimum_organic_slots)
                 VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                 ON CONFLICT DO NOTHING RETURNING *,created_at::text AS created_at_text",
            )
            .bind(current + 1)
            .bind(current)
            .bind(restored_from)
            .bind(actor)
            .bind(key_hash.as_slice())
            .bind(db_int(policy.slots())?)
            .bind(db_int(policy.editorial_limit())?)
            .bind(db_int(policy.personalization_percent())?)
            .bind(db_int(policy.owner_percent())?)
            .bind(db_int(policy.minimum_organic_slots())?)
            .fetch_optional(&mut *tx)
            .await?
            .map(decode)
            .transpose()?
        } else {
            None
        };
        let saved = match inserted {
            Some(saved) => saved,
            None => receipt(&mut tx, actor, &key_hash, command, policy, restored_from)
                .await?
                .ok_or(EditorialError::Conflict)?,
        };
        tx.commit().await?;
        Ok(saved)
    }
}
