//! Account-owned settings, serialized per user and protected by revision CAS.
use super::PgAccounts;
pub use crate::services::profile::Profile;
use crate::services::profile::ProfileUpdate;
use std::collections::HashMap;

#[derive(Debug)]
pub enum ProfileError {
    Stale,
    Duplicate,
    HandleLocked,
    PrivateEmail,
    Unavailable,
}
impl From<sqlx::Error> for ProfileError {
    fn from(error: sqlx::Error) -> Self {
        if matches!(&error, sqlx::Error::Database(db) if db.constraint() == Some("users_public_name_excludes_own_email"))
        {
            Self::PrivateEmail
        } else if matches!(&error, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"))
        {
            Self::Duplicate
        } else {
            Self::Unavailable
        }
    }
}

const MAX_PROFILE_BATCH: usize = 200;
const PUBLIC_HANDLE_SQL: &str = "SELECT u.id,
                    CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                         THEN u.display_name ELSE 'Читатель' END,
                    s.handle
             FROM account_settings s JOIN users u ON u.id=s.user_id
             WHERE s.handle=ANY($1::text[]) AND u.account_state='active'";
const PUBLIC_ADDRESS_SQL: &str =
    "SELECT u.id, CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                         THEN u.display_name END, s.handle
             FROM users u LEFT JOIN account_settings s ON s.user_id=u.id
             WHERE u.id=ANY($1::bigint[]) AND u.account_state='active'";

type ProfileAddressRow = (i64, Option<String>, Option<String>);

fn normalized_public_handle(handle: &str) -> Option<String> {
    let handle = handle.to_ascii_lowercase();
    if !(3..=32).contains(&handle.len())
        || !handle
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.".contains(&byte))
    {
        return None;
    }
    Some(handle)
}

impl PgAccounts {
    /// NEwBOO display-name URLs use trimmed, case-insensitive keys.
    /// PostgreSQL currently permits collisions, so any two folded matches
    /// must deny resolution rather than choose an arbitrary recipient.
    /// Never return email, credentials, access tier or a private profile record.
    pub async fn public_profile_by_display_name(
        &self,
        display_name: &str,
    ) -> Result<Option<(i64, String)>, sqlx::Error> {
        let normalized = display_name.trim();
        if normalized.is_empty() || normalized.chars().count() > 80 {
            return Ok(None);
        }
        let mut rows = sqlx::query_as::<_, (i64, Option<String>)>(
            "SELECT id, CASE WHEN strpos(lower(display_name),email_normalized)=0
                             THEN display_name END
             FROM users
             WHERE account_state='active' AND lower(display_name)=lower($1::text)
             ORDER BY id LIMIT 2",
        )
        .bind(normalized)
        .fetch_all(self.pool())
        .await?;
        Ok(if rows.len() == 1 {
            rows.pop()
                .and_then(|(id, name)| name.map(|name| (id, name)))
        } else {
            None
        })
    }

    /// Unique claimed handles are a separate namespace from mutable names.
    pub async fn public_profile_by_handle(
        &self,
        handle: &str,
    ) -> Result<Option<(i64, String, String)>, sqlx::Error> {
        let Some(handle) = normalized_public_handle(handle) else {
            return Ok(None);
        };
        sqlx::query_as(PUBLIC_HANDLE_SQL)
            .bind(&[handle][..])
            .fetch_optional(self.pool())
            .await
    }

    /// Resolve bounded public handles in input order. Invalid, unknown and
    /// inactive handles have no identity, even in a mixed valid batch.
    pub async fn public_profile_ids_by_handles(
        &self,
        handles: &[&str],
    ) -> Result<Vec<Option<i64>>, sqlx::Error> {
        if handles.len() > MAX_PROFILE_BATCH {
            return Err(sqlx::Error::Protocol(
                "public handle batch too large".into(),
            ));
        }
        let normalized: Vec<_> = handles
            .iter()
            .map(|handle| normalized_public_handle(handle))
            .collect();
        let valid: Vec<_> = normalized.iter().filter_map(Option::as_deref).collect();
        if valid.is_empty() {
            return Ok(vec![None; handles.len()]);
        }
        let rows = sqlx::query_as::<_, (i64, String, String)>(PUBLIC_HANDLE_SQL)
            .bind(&valid)
            .fetch_all(self.pool())
            .await?;
        let ids: HashMap<_, _> = rows
            .into_iter()
            .map(|(id, _, handle)| (handle, id))
            .collect();
        Ok(normalized
            .into_iter()
            .map(|handle| handle.and_then(|handle| ids.get(&handle).copied()))
            .collect())
    }

    /// For redirects from canonical actor-ID writes, not numeric public lookup.
    pub async fn public_profile_address_parts(
        &self,
        user_id: i64,
    ) -> Result<Option<(Option<String>, Option<String>)>, sqlx::Error> {
        let row: Option<ProfileAddressRow> = sqlx::query_as(PUBLIC_ADDRESS_SQL)
            .bind(&[user_id][..])
            .fetch_optional(self.pool())
            .await?;
        Ok(row.map(|(_, name, handle)| (name, handle)))
    }

    /// Labels for already-authorized IDs in a private saved preference row.
    /// Not an API for arbitrary public numeric account lookup.
    pub async fn public_profile_labels(
        &self,
        ids: &[i64],
    ) -> Result<Vec<(i64, String)>, sqlx::Error> {
        if ids.len() > MAX_PROFILE_BATCH {
            return Err(sqlx::Error::Protocol("public label batch too large".into()));
        }
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let rows: Vec<ProfileAddressRow> = sqlx::query_as(PUBLIC_ADDRESS_SQL)
            .bind(ids)
            .fetch_all(self.pool())
            .await?;
        let labels: HashMap<_, _> = rows
            .into_iter()
            .filter_map(|(id, name, handle)| {
                handle
                    .map(|value| format!("@{value}"))
                    .or(name)
                    .map(|label| (id, label))
            })
            .collect();
        Ok(ids
            .iter()
            .filter_map(|id| labels.get(id).map(|label| (*id, label.clone())))
            .collect())
    }

    /// Account-owned display-name projection for private support admin queues.
    pub async fn user_display_names(&self, ids: &[i64]) -> Result<Vec<(i64, String)>, sqlx::Error> {
        if ids.len() > 200 || ids.iter().any(|id| *id <= 0) {
            return Err(sqlx::Error::Protocol("invalid public-name batch".into()));
        }
        sqlx::query_as("SELECT id,display_name FROM users WHERE id=ANY($1)")
            .bind(ids)
            .fetch_all(self.pool())
            .await
    }

    pub async fn profile(&self, user_id: i64) -> Result<Option<Profile>, sqlx::Error> {
        let row: Option<(i64, String, Option<String>, bool, i64)> = sqlx::query_as(
            "SELECT u.id,u.display_name,s.handle,u.adult_enabled,COALESCE(s.revision,0)
             FROM users u LEFT JOIN account_settings s ON s.user_id=u.id WHERE u.id=$1",
        )
        .bind(user_id)
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(|r| Profile {
            user_id: r.0,
            display_name: r.1,
            handle: r.2,
            adult_enabled: r.3,
            revision: r.4,
        }))
    }

    /// The actor comes from the live session; there is no target-user argument.
    pub async fn update_profile(
        &self,
        actor: i64,
        update: &ProfileUpdate,
    ) -> Result<i64, ProfileError> {
        let mut tx = self.pool().begin().await?;
        let email: String =
            sqlx::query_scalar("SELECT email_normalized FROM users WHERE id=$1 FOR UPDATE")
                .bind(actor)
                .fetch_one(&mut *tx)
                .await?;
        let (revision, current_handle): (i64, Option<String>) =
            sqlx::query_as("SELECT revision,handle FROM account_settings WHERE user_id=$1")
                .bind(actor)
                .fetch_optional(&mut *tx)
                .await?
                .unwrap_or((0, None));
        if revision != update.expected_revision {
            return Err(ProfileError::Stale);
        }
        // The first successful claim is permanent on the free settings path.
        // Locking the account serializes claims and other profile writes.
        if let (Some(current), Some(requested)) =
            (current_handle.as_deref(), update.handle.as_deref())
            && current != requested
        {
            return Err(ProfileError::HandleLocked);
        }
        if update.display_name.as_ref().is_some_and(|name| {
            name.to_ascii_lowercase()
                .contains(&email.to_ascii_lowercase())
        }) {
            return Err(ProfileError::PrivateEmail);
        }
        sqlx::query("UPDATE users SET display_name=COALESCE($2,display_name),adult_enabled=COALESCE($3,adult_enabled) WHERE id=$1")
            .bind(actor).bind(&update.display_name).bind(update.adult_enabled).execute(&mut *tx).await?;
        let next: i64 = sqlx::query_scalar(
            "INSERT INTO account_settings(user_id,handle) VALUES($1,NULLIF($2,''))
             ON CONFLICT(user_id) DO UPDATE SET
               handle=COALESCE(account_settings.handle,NULLIF($2,'')),
               revision=account_settings.revision+1,updated_at=now() RETURNING revision",
        )
        .bind(actor)
        .bind(&update.handle)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(next)
    }
}
