//! E-07 / S009: collections and their membership never grant paid or private Book access.
mod book_page;
pub use book_page::{
    BookCollectionPreview, CollectionIndexCard, CollectionPresentation, ProfileCollectionCard,
};
use sqlx::{PgPool, Row};

#[derive(Clone)]
pub struct PgBookCollections {
    pool: PgPool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionError {
    Invalid,
    NotFound,
    Conflict,
    RateLimited,
    Unavailable,
}
impl From<sqlx::Error> for CollectionError {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookCollection {
    pub id: i64,
    pub owner_user_id: i64,
    pub title: String,
    pub description: String,
    pub visibility: String,
    pub revision: i64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionBook {
    pub id: i64,
    pub title: String,
}
#[derive(Debug)]
pub struct CollectionDetail {
    pub collection: BookCollection,
    pub books: Vec<CollectionBook>,
    pub viewer_is_owner: bool,
}
fn clean_title(title: &str) -> Result<&str, CollectionError> {
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 160 || trimmed.contains('\0') {
        return Err(CollectionError::Invalid);
    }
    Ok(trimmed)
}
fn valid_visibility(visibility: &str) -> bool {
    matches!(visibility, "private" | "public")
}
fn row_collection(row: sqlx::postgres::PgRow) -> Result<BookCollection, CollectionError> {
    Ok(BookCollection {
        id: row.try_get("id")?,
        owner_user_id: row.try_get("owner_user_id")?,
        title: row.try_get("title")?,
        description: row.try_get("description")?,
        visibility: row.try_get("visibility")?,
        revision: row.try_get("revision")?,
    })
}
impl PgBookCollections {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// An actor comes from a checked session; replay of the same form key is idempotent.
    pub async fn create(
        &self,
        actor: i64,
        title: &str,
        visibility: &str,
        request_key: &str,
    ) -> Result<BookCollection, CollectionError> {
        self.create_inner(actor, title, visibility, request_key, None)
            .await
    }

    /// The new collection and its first item commit together. Replaying a
    /// form cannot add another book to an existing collection.
    pub async fn create_for_book(
        &self,
        actor: i64,
        title: &str,
        visibility: &str,
        request_key: &str,
        book: i64,
    ) -> Result<BookCollection, CollectionError> {
        if book <= 0 {
            return Err(CollectionError::Invalid);
        }
        self.create_inner(actor, title, visibility, request_key, Some(book))
            .await
    }

    async fn create_inner(
        &self,
        actor: i64,
        title: &str,
        visibility: &str,
        request_key: &str,
        initial_book: Option<i64>,
    ) -> Result<BookCollection, CollectionError> {
        let title = clean_title(title)?;
        if actor <= 0
            || !valid_visibility(visibility)
            || request_key.len() != 43
            || !request_key
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-' || ch == b'_')
        {
            return Err(CollectionError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        let active: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?;
        if active.is_none() {
            return Err(CollectionError::NotFound);
        }
        let inserted = sqlx::query(
            "INSERT INTO social_book_collections(owner_user_id,title,visibility,request_key)
             VALUES ($1,$2,$3,$4)
             ON CONFLICT(owner_user_id,request_key) WHERE request_key IS NOT NULL DO NOTHING
             RETURNING id,owner_user_id,title,description,visibility,revision",
        )
        .bind(actor)
        .bind(title)
        .bind(visibility)
        .bind(request_key)
        .fetch_optional(&mut *tx)
        .await?;
        let is_new = inserted.is_some();
        let row = match inserted {
            Some(row) => row,
            None => {
                let found = sqlx::query(
                    "SELECT id,owner_user_id,title,description,visibility,revision
                     FROM social_book_collections
                     WHERE owner_user_id=$1 AND request_key=$2 AND deleted_at IS NULL FOR UPDATE",
                )
                .bind(actor)
                .bind(request_key)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(CollectionError::Conflict)?;
                if found.try_get::<String, _>("title")? != title
                    || found.try_get::<String, _>("visibility")? != visibility
                {
                    return Err(CollectionError::Conflict);
                }
                found
            }
        };
        let mut collection = row_collection(row)?;
        if let Some(book) = initial_book {
            let visible: Option<i64> = sqlx::query_scalar(
                "SELECT b.id FROM books b
                 JOIN users viewer ON viewer.id=$2 AND viewer.account_state='active'
                 WHERE b.id=$1
                   AND b.visibility='public' AND b.visibility_status='active'
                   AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                   AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g
                     WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active FOR SHARE OF g)))
                   AND NOT b.is_deleted AND NOT b.admin_hold
                   FOR SHARE OF b,viewer",
            )
            .bind(book)
            .bind(actor)
            .fetch_optional(&mut *tx)
            .await?;
            if visible.is_none() {
                return Err(CollectionError::NotFound);
            }
            if is_new {
                sqlx::query(
                    "INSERT INTO social_book_collection_items(collection_id,book_id)
                     VALUES ($1,$2)",
                )
                .bind(collection.id)
                .bind(book)
                .execute(&mut *tx)
                .await?;
                collection.revision = sqlx::query_scalar(
                    "UPDATE social_book_collections SET revision=revision+1,
                     updated_at=clock_timestamp() WHERE id=$1 RETURNING revision",
                )
                .bind(collection.id)
                .fetch_one(&mut *tx)
                .await?;
            } else {
                let present: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM social_book_collection_items
                     WHERE collection_id=$1 AND book_id=$2)",
                )
                .bind(collection.id)
                .bind(book)
                .fetch_one(&mut *tx)
                .await?;
                if !present {
                    return Err(CollectionError::Conflict);
                }
            }
        }
        tx.commit().await?;
        Ok(collection)
    }

    pub async fn list(&self, viewer: Option<i64>) -> Result<Vec<BookCollection>, CollectionError> {
        let rows = sqlx::query(
            "SELECT id,owner_user_id,title,description,visibility,revision
             FROM social_book_collections
             WHERE deleted_at IS NULL AND (visibility='public' OR owner_user_id=$1)
             ORDER BY id DESC LIMIT 50",
        )
        .bind(viewer.unwrap_or(0))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_collection).collect()
    }

    /// A bounded, owner-scoped selection list using the actor's current age rights.
    pub async fn find_addable_books(
        &self,
        actor: i64,
        collection_id: i64,
        query: &str,
    ) -> Result<Vec<CollectionBook>, CollectionError> {
        let search = query.trim();
        if actor <= 0 || collection_id <= 0 || !(2..=80).contains(&search.chars().count()) {
            return Err(CollectionError::Invalid);
        }
        let rows = sqlx::query(
            "SELECT b.id,b.title FROM books AS b
             JOIN social_book_collections AS c ON c.id=$2 AND c.owner_user_id=$1
               AND c.deleted_at IS NULL
             JOIN users viewer ON viewer.id=$1 AND viewer.account_state='active'
             WHERE b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g
                     WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active)))
               AND NOT b.is_deleted AND NOT b.admin_hold
               AND strpos(lower(b.title),lower($3))>0
               AND NOT EXISTS (
                   SELECT 1 FROM social_book_collection_items AS i
                   WHERE i.collection_id=c.id AND i.book_id=b.id
               )
             ORDER BY b.id DESC LIMIT 20",
        )
        .bind(actor)
        .bind(collection_id)
        .bind(search)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok(CollectionBook {
                    id: r.try_get("id")?,
                    title: r.try_get("title")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(CollectionError::from)
    }

    /// A hidden collection is indistinguishable from a missing one to strangers.
    /// Filter Book metadata by current viewer rights before ordering and LIMIT.
    /// A collection never grants reading rights; missing age rights fail closed.
    pub async fn detail(
        &self,
        viewer: Option<i64>,
        id: i64,
    ) -> Result<CollectionDetail, CollectionError> {
        if id <= 0 {
            return Err(CollectionError::NotFound);
        }
        let viewer = viewer.unwrap_or(0);
        let row = sqlx::query(
            "SELECT id,owner_user_id,title,description,visibility,revision
             FROM social_book_collections
             WHERE id=$1 AND deleted_at IS NULL
             AND (visibility='public' OR owner_user_id=$2)",
        )
        .bind(id)
        .bind(viewer)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(CollectionError::NotFound)?;
        let collection = row_collection(row)?;
        let rows = sqlx::query(
            "SELECT b.id,b.title FROM social_book_collection_items i
             JOIN books b ON b.id=i.book_id
             JOIN social_book_collections c ON c.id=i.collection_id
             LEFT JOIN users viewer ON viewer.id=$2 AND viewer.account_state='active'
             WHERE i.collection_id=$1 AND c.deleted_at IS NULL
               AND (c.visibility='public' OR c.owner_user_id=$2)
               AND b.visibility='public'
               AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g
                     WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active)))
               AND NOT b.is_deleted AND NOT b.admin_hold
             ORDER BY i.added_at,i.book_id LIMIT 100",
        )
        .bind(id)
        .bind(viewer)
        .fetch_all(&self.pool)
        .await?;
        let books = rows
            .into_iter()
            .map(|r| {
                Ok(CollectionBook {
                    id: r.try_get("id")?,
                    title: r.try_get("title")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()?;
        Ok(CollectionDetail {
            viewer_is_owner: collection.owner_user_id == viewer,
            collection,
            books,
        })
    }

    async fn lock_owned(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        actor: i64,
        id: i64,
        expected: i64,
    ) -> Result<(), CollectionError> {
        if actor <= 0 || id <= 0 || expected <= 0 {
            return Err(CollectionError::Invalid);
        }
        let actual: Option<i64> = sqlx::query_scalar(
            "SELECT revision FROM social_book_collections
             WHERE id=$1 AND owner_user_id=$2 AND deleted_at IS NULL FOR UPDATE",
        )
        .bind(id)
        .bind(actor)
        .fetch_optional(&mut **tx)
        .await?;
        match actual {
            None => Err(CollectionError::NotFound),
            Some(revision) if revision != expected => Err(CollectionError::Conflict),
            Some(_) => Ok(()),
        }
    }

    pub async fn update_metadata_if_current(
        &self,
        actor: i64,
        id: i64,
        expected: i64,
        title: &str,
        visibility: &str,
    ) -> Result<i64, CollectionError> {
        let title = clean_title(title)?;
        if !valid_visibility(visibility) {
            return Err(CollectionError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        Self::lock_owned(&mut tx, actor, id, expected).await?;
        let revision: i64 = sqlx::query_scalar(
            "UPDATE social_book_collections SET title=$2,visibility=$3,
             revision=revision+1,updated_at=clock_timestamp()
             WHERE id=$1 RETURNING revision",
        )
        .bind(id)
        .bind(title)
        .bind(visibility)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(revision)
    }

    pub async fn add_book(
        &self,
        actor: i64,
        id: i64,
        expected: i64,
        book_id: i64,
    ) -> Result<i64, CollectionError> {
        if book_id <= 0 {
            return Err(CollectionError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        Self::lock_owned(&mut tx, actor, id, expected).await?;
        // Recheck the actor and independent age grants inside the mutation.
        // Lock the qualifying account, Book and (for 21+) grant until commit.
        let visible: Option<i64> = sqlx::query_scalar(
            "SELECT b.id FROM books b
             JOIN users viewer ON viewer.id=$2 AND viewer.account_state='active'
             WHERE b.id=$1 AND b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g
                     WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active FOR SHARE OF g)))
               AND NOT b.is_deleted AND NOT b.admin_hold FOR SHARE OF b,viewer",
        )
        .bind(book_id)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?;
        if visible.is_none() {
            return Err(CollectionError::NotFound);
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM social_book_collection_items WHERE collection_id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if count >= 100 {
            return Err(CollectionError::Invalid);
        }
        let inserted = sqlx::query(
            "INSERT INTO social_book_collection_items(collection_id,book_id)
             VALUES ($1,$2) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(book_id)
        .execute(&mut *tx)
        .await?;
        let revision = if inserted.rows_affected() == 1 {
            sqlx::query_scalar::<_, i64>(
                "UPDATE social_book_collections SET revision=revision+1,
                 updated_at=clock_timestamp() WHERE id=$1 RETURNING revision",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
        } else {
            expected
        };
        tx.commit().await?;
        Ok(revision)
    }

    pub async fn remove_book_if_current(
        &self,
        actor: i64,
        id: i64,
        expected: i64,
        book_id: i64,
    ) -> Result<i64, CollectionError> {
        if book_id <= 0 {
            return Err(CollectionError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        Self::lock_owned(&mut tx, actor, id, expected).await?;
        let deleted = sqlx::query(
            "DELETE FROM social_book_collection_items WHERE collection_id=$1 AND book_id=$2",
        )
        .bind(id)
        .bind(book_id)
        .execute(&mut *tx)
        .await?;
        let revision = if deleted.rows_affected() == 1 {
            sqlx::query_scalar::<_, i64>(
                "UPDATE social_book_collections SET revision=revision+1,
                 updated_at=clock_timestamp() WHERE id=$1 RETURNING revision",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
        } else {
            expected
        };
        tx.commit().await?;
        Ok(revision)
    }

    pub async fn delete_owned_collection(
        &self,
        actor: i64,
        id: i64,
        expected: i64,
    ) -> Result<(), CollectionError> {
        let mut tx = self.pool.begin().await?;
        Self::lock_owned(&mut tx, actor, id, expected).await?;
        sqlx::query(
            "UPDATE social_book_collections
             SET deleted_at=clock_timestamp(),revision=revision+1,updated_at=clock_timestamp()
             WHERE id=$1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// A public collection card, with at most four viewer-visible book previews.
/// Private/deleted collections and hidden books never enter this projection.
#[derive(Clone, Debug)]
pub struct CollectionHomePreview {
    pub id: i64,
    pub title: String,
    pub visible_count: i64,
    pub book_ids: Vec<i64>,
}

impl PgBookCollections {
    pub async fn home_previews(
        &self,
        digest: Option<&[u8; 32]>,
    ) -> Result<Vec<CollectionHomePreview>, CollectionError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET LOCAL statement_timeout='100ms'")
            .execute(&mut *tx)
            .await?;
        let rows = sqlx::query(
            "WITH viewer AS MATERIALIZED (
               SELECT u.id,u.adult_enabled FROM sessions s
               JOIN users u ON u.id=s.user_id AND u.account_state='active'
               WHERE s.token_hash=$1::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
             ), heads AS MATERIALIZED (
               SELECT id,title FROM social_book_collections
               WHERE visibility='public' AND deleted_at IS NULL
               ORDER BY id DESC LIMIT 24
             )
             SELECT h.id,h.title,p.visible_count,p.book_ids
             FROM heads h CROSS JOIN LATERAL (
               SELECT max(x.total_visible) AS visible_count,array_agg(x.id ORDER BY x.added_at,x.id) AS book_ids
               FROM (
                 SELECT b.id,i.added_at,count(*) OVER() AS total_visible
                 FROM social_book_collection_items i JOIN books b ON b.id=i.book_id
                 LEFT JOIN viewer v ON true
                 WHERE i.collection_id=h.id
                   AND b.visibility='public' AND b.visibility_status='active'
                   AND (
                     b.access_level='basic'
                     OR (b.access_level='adult' AND v.adult_enabled)
                     OR (b.access_level='pro_adult' AND EXISTS (
                       SELECT 1 FROM user_level_grants g
                       WHERE g.user_id=v.id AND g.level='pro_adult' AND g.is_active
                     ))
                   )
                   AND NOT EXISTS (
                     SELECT 1 FROM rec_book_preferences p WHERE p.user_id=v.id
                       AND p.book_id=b.id AND p.hidden AND p.expires_at>now()
                   )
                   AND NOT EXISTS (
                     SELECT 1 FROM rec_topic_preferences p WHERE p.user_id=v.id
                       AND (b.genres && p.excluded_genres OR b.tags && p.excluded_tags
                         OR b.fandoms && p.excluded_fandoms
                         OR b.owner_user_id=ANY(p.excluded_owner_ids))
                   )
                   AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                   AND NOT b.admin_hold AND NOT b.is_deleted
                 ORDER BY i.added_at,b.id LIMIT 4
               ) x
             ) p
             WHERE p.visible_count>0 ORDER BY h.id DESC LIMIT 8",
        )
        .bind(digest.map(|digest| digest.as_slice()))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.into_iter()
            .map(|r| {
                Ok(CollectionHomePreview {
                    id: r.try_get("id")?,
                    title: r.try_get("title")?,
                    visible_count: r.try_get("visible_count")?,
                    book_ids: r.try_get("book_ids")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(CollectionError::from)
    }
}
