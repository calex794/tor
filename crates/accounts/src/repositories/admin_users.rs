//! Bounded administrator-only account registry. No credentials, email
//! addresses, raw IP addresses or message bodies are projected.
use super::PgAccounts;

#[derive(Debug, PartialEq, Eq)]
pub enum AdminUsersError {
    Invalid,
    Denied,
    Unavailable,
}

impl From<sqlx::Error> for AdminUsersError {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}

#[derive(Clone, Copy)]
pub struct UserCursor<'a> {
    pub key: &'a str,
    pub id: i64,
    pub backwards: bool,
}

#[derive(Clone, Copy)]
pub struct UserFilters<'a> {
    pub target: Option<i64>,
    pub search: Option<&'a str>,
    pub role: Option<&'a str>,
    pub state: Option<&'a str>,
    pub creation: Option<bool>,
    pub conversations: Option<bool>,
    pub sort: &'a str,
    pub cursor: Option<UserCursor<'a>>,
    pub size: u16,
}

impl UserFilters<'_> {
    pub fn validate(&self) -> Result<(), AdminUsersError> {
        if self.target.is_some_and(|id| id <= 0)
            || self
                .search
                .is_some_and(|q| q.chars().count() > 80 || q.contains('\0'))
            || self.role.is_some_and(|r| {
                !matches!(r, "user" | "author" | "moderator" | "administrator")
            })
            || self
                .state
                .is_some_and(|s| !matches!(s, "active" | "suspended" | "closed"))
            || !matches!(self.sort, "newest" | "oldest" | "name" | "login")
            || !matches!(self.size, 20 | 50 | 100)
            || self.cursor.is_some_and(|c| {
                c.id <= 0 || c.key.len() > 512 || c.key.contains('\0')
            })
            || (self.target.is_some() && self.cursor.is_some())
        {
            return Err(AdminUsersError::Invalid);
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
pub struct AdminUserRow {
    pub id: i64,
    pub name: String,
    pub roles: Vec<String>,
    pub account_state: String,
    pub can_create_books: bool,
    pub created_msk: String,
    pub last_login_msk: Option<String>,
    pub books: i64,
    pub sessions: i64,
    pub conversations: i64,
    pub sort_key: String,
}

impl AdminUserRow {
    pub fn administrator(&self) -> bool {
        self.roles.iter().any(|role| role == "administrator")
    }

    pub fn effective_creation(&self) -> bool {
        self.account_state == "active" && (self.can_create_books || self.administrator())
    }
}

pub struct AdminUsersPage {
    pub actor: i64,
    pub rows: Vec<AdminUserRow>,
    pub has_previous: bool,
    pub has_next: bool,
}

impl PgAccounts {
    /// The session, actor and exact administrator role remain locked until
    /// the bounded registry and its existing mail-metadata audit commit.
    pub async fn administrator_users(
        &self,
        digest: &[u8; 32],
        filters: UserFilters<'_>,
    ) -> Result<AdminUsersPage, AdminUsersError> {
        filters.validate()?;
        let mut tx = self.pool().begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '1500ms'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL lock_timeout = '250ms'")
            .execute(&mut *tx)
            .await?;
        let actor: i64 = sqlx::query_scalar(
            "SELECT u.id FROM sessions s
             JOIN users u ON u.id=s.user_id
             JOIN account_roles r ON r.user_id=u.id
             WHERE s.token_hash=$1 AND s.revoked_at IS NULL
               AND s.expires_at>now() AND u.account_state='active'
               AND r.role='administrator' AND r.is_active
             FOR SHARE OF s,u,r",
        )
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AdminUsersError::Denied)?;
        let search = filters.search.map(str::trim).filter(|q| !q.is_empty());
        let search_id = search.and_then(|q| q.parse::<i64>().ok());
        let backwards = filters.cursor.is_some_and(|c| c.backwards);
        let descending = matches!(filters.sort, "newest" | "login") != backwards;
        let mut rows: Vec<AdminUserRow> = sqlx::query_as(include_str!("admin_users/registry.sql"))
            .bind(filters.target)
            .bind(search)
            .bind(search_id)
            .bind(filters.role)
            .bind(filters.state)
            .bind(filters.creation)
            .bind(filters.conversations)
            .bind(filters.sort)
            .bind(descending)
            .bind(filters.cursor.map(|c| c.key))
            .bind(filters.cursor.map(|c| c.id))
            .bind(i64::from(filters.size) + 1)
            .fetch_all(&mut *tx)
            .await?;
        let limit = usize::from(filters.size);
        let extra = rows.len() > limit;
        rows.truncate(limit);
        if backwards {
            rows.reverse();
        }

        // Reuse the immutable E-08 mail metadata audit (no message content).
        // Its original per-record limit is 50; a 100-row page uses two
        // audit entries in the same transaction, never a partial audit.
        let counts: Vec<i32> = if rows.is_empty() {
            vec![0]
        } else {
            rows.chunks(50).map(|chunk| chunk.len() as i32).collect()
        };
        sqlx::query(
            "INSERT INTO social_mail_admin_access_audit
             (admin_user_id,action,result_count)
             SELECT $1,'search_mail_users',n FROM unnest($2::int[]) AS counts(n)",
        )
        .bind(actor)
        .bind(&counts)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(AdminUsersPage {
            actor,
            rows,
            has_previous: if backwards {
                extra
            } else {
                filters.cursor.is_some()
            },
            has_next: if backwards {
                filters.cursor.is_some()
            } else {
                extra
            },
        })
    }
}
