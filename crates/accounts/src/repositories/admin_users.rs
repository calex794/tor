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
            || self
                .role
                .is_some_and(|r| !matches!(r, "user" | "author" | "moderator" | "administrator"))
            || self
                .state
                .is_some_and(|s| !matches!(s, "active" | "suspended" | "closed"))
            || !matches!(self.sort, "newest" | "oldest" | "name" | "login")
            || !matches!(self.size, 20 | 50 | 100)
            || self
                .cursor
                .is_some_and(|c| c.id <= 0 || c.key.len() > 512 || c.key.contains('\0'))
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

pub(super) async fn lock_administrator(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    digest: &[u8; 32],
) -> Result<i64, AdminUsersError> {
    sqlx::query_scalar(
        "SELECT u.id FROM sessions s
         JOIN users u ON u.id=s.user_id
         JOIN account_roles r ON r.user_id=u.id
         WHERE s.token_hash=$1 AND s.revoked_at IS NULL
           AND s.expires_at>now() AND u.account_state='active'
           AND r.role='administrator' AND r.is_active
         FOR SHARE OF s,u,r",
    )
    .bind(digest.as_slice())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AdminUsersError::Denied)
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
        let actor = lock_administrator(&mut tx, digest).await?;
        let search = filters.search.map(str::trim).filter(|q| !q.is_empty());
        let search_id = search.and_then(|q| q.parse::<i64>().ok());
        let backwards = filters.cursor.is_some_and(|c| c.backwards);
        let descending = matches!(filters.sort, "newest" | "login") != backwards;
        let mut rows: Vec<AdminUserRow> = sqlx::query_as(REGISTRY_SQL)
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

// Kept in the Rust source so isolated architecture fixtures review the exact SQL.
const REGISTRY_SQL: &str = r#"
-- No private message text, raw IPs, credentials or email fields are returned.
-- Exact ID or literal case-insensitive name/handle search. The page is bounded
-- before the counts for books, sessions and direct conversations are calculated.
WITH candidates AS (
    SELECT u.id,u.created_at,u.account_state,u.can_create_books,
           COALESCE('@'||s.handle,
               CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                    THEN u.display_name END,'Пользователь') AS name,
           ARRAY(SELECT r.role FROM account_roles r
                 WHERE r.user_id=u.id AND r.is_active ORDER BY r.role) AS roles,
           CASE WHEN $8::text='login' THEN (
                SELECT max(e.created_at) FROM account_login_events e WHERE e.user_id=u.id
           ) END AS sort_login
    FROM users u
    LEFT JOIN account_settings s ON s.user_id=u.id
    WHERE ($1::bigint IS NULL OR u.id=$1)
      AND ($2::text IS NULL
           OR ($3::bigint IS NOT NULL AND u.id=$3)
           OR ($3 IS NULL AND (
                position(lower(NULLIF(ltrim($2,'@'),'')) in lower(s.handle))>0
                OR (strpos(lower(u.display_name),u.email_normalized)=0
                    AND position(lower($2) in lower(u.display_name))>0)
           )))
      AND ($5::text IS NULL OR u.account_state=$5)
      AND ($7::boolean IS NULL OR $7=(
          EXISTS(SELECT 1 FROM social_conversations c WHERE c.user_low=u.id)
          OR EXISTS(SELECT 1 FROM social_conversations c WHERE c.user_high=u.id)
      ))
), matched AS (
    SELECT c.*,
           CASE $8
             WHEN 'name' THEN lower(c.name)
             WHEN 'login' THEN COALESCE(
                 to_char(c.sort_login AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS.US'),'')
             ELSE to_char(c.created_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS.US')
           END COLLATE "C" AS sort_key
    FROM candidates c
    WHERE ($4::text IS NULL OR ($4='user' AND cardinality(c.roles)=0) OR $4=ANY(c.roles))
      AND ($6::boolean IS NULL OR $6=(
          c.account_state='active' AND (c.can_create_books OR 'administrator'=ANY(c.roles))
      ))
), page AS (
    SELECT m.* FROM matched m
    WHERE ($10::text IS NULL
           OR ($9::boolean AND (m.sort_key,m.id)<($10 COLLATE "C",$11::bigint))
           OR (NOT $9 AND (m.sort_key,m.id)>($10 COLLATE "C",$11)))
    ORDER BY
        CASE WHEN $9 THEN m.sort_key END DESC,
        CASE WHEN $9 THEN m.id END DESC,
        CASE WHEN NOT $9 THEN m.sort_key END ASC,
        CASE WHEN NOT $9 THEN m.id END ASC
    LIMIT $12
)
SELECT p.id,p.name,p.roles,p.account_state,p.can_create_books,p.sort_key,
       to_char(p.created_at AT TIME ZONE 'Europe/Moscow','YYYY-MM-DD HH24:MI') AS created_msk,
       to_char((SELECT max(e.created_at) FROM account_login_events e WHERE e.user_id=p.id)
           AT TIME ZONE 'Europe/Moscow','YYYY-MM-DD HH24:MI') AS last_login_msk,
       (SELECT count(*) FROM books b
        WHERE b.owner_user_id=p.id AND NOT b.is_deleted
          AND b.lifecycle_status<>'ordinary_deleted') AS books,
       (SELECT count(*) FROM sessions s
        WHERE s.user_id=p.id AND s.revoked_at IS NULL AND s.expires_at>now()) AS sessions,
       (SELECT count(*) FROM social_conversations c WHERE c.user_low=p.id)
         +(SELECT count(*) FROM social_conversations c WHERE c.user_high=p.id) AS conversations
FROM page p
ORDER BY
    CASE WHEN $9 THEN p.sort_key END DESC,
    CASE WHEN $9 THEN p.id END DESC,
    CASE WHEN NOT $9 THEN p.sort_key END ASC,
    CASE WHEN NOT $9 THEN p.id END ASC
"#;

#[derive(sqlx::FromRow)]
pub struct AdminOwnedBook {
    pub id: i64,
    pub title: String,
    pub visibility: String,
    pub visibility_status: String,
    pub admin_hold: bool,
    pub lifecycle_status: String,
}

pub struct AdminOwnedBooksPage {
    pub rows: Vec<AdminOwnedBook>,
    pub has_previous: bool,
    pub has_next: bool,
}

impl PgAccounts {
    /// Owner identity is exact: a colliding book ID must never match.
    /// No deleted books, chapter bodies, storage keys or author mutations.
    pub async fn administrator_owned_books(
        &self,
        digest: &[u8; 32],
        owner: i64,
        before: Option<i64>,
        after: Option<i64>,
    ) -> Result<AdminOwnedBooksPage, AdminUsersError> {
        if owner <= 0
            || before.is_some_and(|id| id <= 0)
            || after.is_some_and(|id| id <= 0)
            || (before.is_some() && after.is_some())
        {
            return Err(AdminUsersError::Invalid);
        }
        let mut tx = self.pool().begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '500ms'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL lock_timeout = '250ms'")
            .execute(&mut *tx)
            .await?;
        lock_administrator(&mut tx, digest).await?;
        let backwards = after.is_some();
        let mut rows: Vec<AdminOwnedBook> = sqlx::query_as(
            "SELECT id,title,visibility,visibility_status,admin_hold,lifecycle_status
             FROM books
             WHERE owner_user_id=$1 AND NOT is_deleted
               AND lifecycle_status<>'ordinary_deleted'
               AND ($2::bigint IS NULL OR id<$2)
               AND ($3::bigint IS NULL OR id>$3)
             ORDER BY CASE WHEN $3 IS NULL THEN id END DESC,
                      CASE WHEN $3 IS NOT NULL THEN id END ASC
             LIMIT 21",
        )
        .bind(owner)
        .bind(before)
        .bind(after)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let extra = rows.len() > 20;
        rows.truncate(20);
        if backwards {
            rows.reverse();
        }
        Ok(AdminOwnedBooksPage {
            rows,
            has_previous: if backwards { extra } else { before.is_some() },
            has_next: if backwards { after.is_some() } else { extra },
        })
    }
}
