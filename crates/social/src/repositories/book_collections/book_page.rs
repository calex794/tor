//! Bounded reverse lookup and collection selection for the book page.
use super::{row_collection, BookCollection, CollectionError, PgBookCollections};
use sqlx::Row;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookCollectionPreview {
    pub id: i64,
    pub title: String,
    /// Available for the first three rows, never counts private/held books.
    pub visible_books: Option<i64>,
    pub cover_book_ids: Vec<i64>,
}

/// Public collection preview, scoped to the visitor's live catalogue tier.
#[derive(Debug, Clone)]
pub struct ProfileCollectionCard {
    pub id: i64,
    pub title: String,
    pub visible_books: i64,
    pub book_ids: Vec<i64>,
    pub rating_count: i64,
    pub average_rating: Option<f64>,
}

/// Bounded, viewer-authorized cover metadata for a collection detail.
#[derive(Debug)]
pub struct CollectionPresentation {
    pub owner_name: Option<String>,
    pub cover_book_ids: Vec<i64>,
}

impl PgBookCollections {
    pub async fn presentation(
        &self,
        id: i64,
        viewer: Option<i64>,
        book_ids: &[i64],
    ) -> Result<CollectionPresentation, CollectionError> {
        if id <= 0 || book_ids.len() > 100 {
            return Err(CollectionError::Invalid);
        }
        let row = sqlx::query(
            "SELECT CASE WHEN strpos(lower(owner.display_name),owner.email_normalized)=0
                         THEN owner.display_name END AS owner_name,
                    ARRAY(SELECT b.id FROM social_book_collection_items i
                          JOIN books b ON b.id=i.book_id
                          WHERE i.collection_id=c.id AND b.id=ANY($3::bigint[])
                            AND b.visibility='public' AND b.visibility_status='active'
                            AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                            AND NOT b.is_deleted AND NOT b.admin_hold
                            AND (b.access_level='basic'
                              OR (b.access_level='adult' AND viewer.adult_enabled)
                              OR (b.access_level='pro_adult' AND EXISTS (
                                  SELECT 1 FROM user_level_grants g
                                  WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active)))
                            AND EXISTS (
                                SELECT 1 FROM book_cover_slots s
                                JOIN cover_variant_jobs j ON j.id=s.job_id AND j.book_id=b.id
                                JOIN cover_variants v ON v.job_id=j.id AND v.variant_name='card'
                                WHERE s.book_id=b.id AND NOT s.is_withdrawn
                                  AND b.access_level='basic' AND b.owner_user_id=j.actor_user_id
                                  AND j.status='done')
                          ORDER BY i.added_at,i.book_id LIMIT 100) AS covers
             FROM social_book_collections c
             LEFT JOIN users owner ON owner.id=c.owner_user_id AND owner.account_state='active'
             LEFT JOIN users viewer ON viewer.id=$2 AND viewer.account_state='active'
             WHERE c.id=$1 AND c.deleted_at IS NULL
               AND (c.visibility='public' OR c.owner_user_id=viewer.id)",
        )
        .bind(id)
        .bind(viewer.unwrap_or(0))
        .bind(book_ids)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(CollectionError::NotFound)?;
        Ok(CollectionPresentation {
            owner_name: row.try_get("owner_name")?,
            cover_book_ids: row.try_get("covers")?,
        })
    }

    /// Current viewer rights, never the age category supplied by the client.
    pub async fn visible_book_title(
        &self,
        book: i64,
        viewer: Option<i64>,
    ) -> Result<Option<String>, CollectionError> {
        if book <= 0 {
            return Err(CollectionError::Invalid);
        }
        Ok(sqlx::query_scalar(
            "SELECT b.title FROM books b
             LEFT JOIN users viewer ON viewer.id=$2 AND viewer.account_state='active'
             WHERE b.id=$1 AND b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g
                     WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active)))
               AND NOT b.is_deleted AND NOT b.admin_hold",
        )
        .bind(book)
        .bind(viewer.unwrap_or(0))
        .fetch_optional(&self.pool)
        .await?)
    }

    /// At most 50 public entries and one lookahead. The reverse membership
    /// index starts with book_id. Only the first three need cover previews.
    pub async fn public_containing_book(
        &self,
        book: i64,
        before: Option<i64>,
        viewer: Option<i64>,
    ) -> Result<Vec<BookCollectionPreview>, CollectionError> {
        if book <= 0 || before.is_some_and(|id| id <= 0) {
            return Err(CollectionError::Invalid);
        }
        let rows = sqlx::query(
            "WITH selected AS MATERIALIZED (
               SELECT c.id,c.title FROM social_book_collection_items i
               JOIN social_book_collections c ON c.id=i.collection_id
               JOIN users u ON u.id=c.owner_user_id AND u.account_state='active'
               JOIN books b ON b.id=i.book_id
               LEFT JOIN users viewer ON viewer.id=$3 AND viewer.account_state='active'
               WHERE i.book_id=$1 AND c.visibility='public' AND c.deleted_at IS NULL
                 AND b.visibility='public' AND b.visibility_status='active'
                 AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                 AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g
                     WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active))) AND NOT b.is_deleted AND NOT b.admin_hold
                 AND ($2::bigint IS NULL OR c.id<$2)
               ORDER BY c.id DESC LIMIT 51
             ), ranked AS (
               SELECT id,title,row_number() OVER (ORDER BY id DESC) AS position
               FROM selected
             )
             SELECT c.id,c.title,p.visible_books,
                    COALESCE(p.cover_ids,ARRAY[]::bigint[]) AS cover_ids
             FROM ranked c
             LEFT JOIN LATERAL (
               SELECT count(*) AS visible_books,
                      (array_agg(b.id ORDER BY i.added_at DESC,b.id DESC))[1:2] AS cover_ids
               FROM social_book_collection_items i JOIN books b ON b.id=i.book_id
               LEFT JOIN users viewer ON viewer.id=$3 AND viewer.account_state='active'
               WHERE c.position<=3 AND i.collection_id=c.id
                 AND b.visibility='public' AND b.visibility_status='active'
                 AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                 AND (b.access_level='basic'
                 OR (b.access_level='adult' AND viewer.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g
                     WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active))) AND NOT b.is_deleted AND NOT b.admin_hold
             ) p ON c.position<=3
             ORDER BY c.id DESC",
        )
        .bind(book)
        .bind(before)
        .bind(viewer.unwrap_or(0))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok(BookCollectionPreview {
                    id: r.try_get("id")?,
                    title: r.try_get("title")?,
                    visible_books: r.try_get("visible_books")?,
                    cover_book_ids: r.try_get("cover_ids")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(CollectionError::from)
    }

    /// Selection uses the caller's verified actor, never the public list.
    /// Full collections and existing memberships are not offered again.
    pub async fn own_addable_collections(
        &self,
        actor: i64,
        book: i64,
        before: Option<i64>,
    ) -> Result<Vec<BookCollection>, CollectionError> {
        if actor <= 0 || book <= 0 || before.is_some_and(|id| id <= 0) {
            return Err(CollectionError::Invalid);
        }
        let rows = sqlx::query(
            "SELECT c.id,c.owner_user_id,c.title,c.description,c.visibility,c.revision
             FROM social_book_collections c
             JOIN users u ON u.id=c.owner_user_id AND u.account_state='active'
             WHERE c.owner_user_id=$1 AND c.deleted_at IS NULL
               AND ($3::bigint IS NULL OR c.id<$3)
               AND EXISTS(SELECT 1 FROM books b WHERE b.id=$2
                   AND b.visibility='public' AND b.visibility_status='active'
                   AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                   AND (b.access_level='basic'
                 OR (b.access_level='adult' AND u.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g
                     WHERE g.user_id=u.id AND g.level='pro_adult' AND g.is_active))) AND NOT b.is_deleted AND NOT b.admin_hold)
               AND NOT EXISTS(SELECT 1 FROM social_book_collection_items i
                   WHERE i.collection_id=c.id AND i.book_id=$2)
               AND NOT EXISTS(SELECT 1 FROM social_book_collection_items i
                   WHERE i.collection_id=c.id OFFSET 99 LIMIT 1)
             ORDER BY c.id DESC LIMIT 51",
        )
        .bind(actor)
        .bind(book)
        .bind(before)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_collection).collect()
    }
}

impl PgBookCollections {
    /// Profile shelves are public-only, including on the owner's public page.
    pub async fn public_by_owner(
        &self,
        owner: i64,
    ) -> Result<Vec<BookCollection>, CollectionError> {
        if owner <= 0 {
            return Err(CollectionError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '750ms'")
            .execute(&mut *tx)
            .await?;
        let rows = sqlx::query(
            "SELECT c.id,c.owner_user_id,c.title,c.description,c.visibility,c.revision
             FROM social_book_collections c
             JOIN users u ON u.id=c.owner_user_id AND u.account_state='active'
             WHERE c.owner_user_id=$1 AND c.visibility='public' AND c.deleted_at IS NULL
             ORDER BY c.id DESC LIMIT 12",
        )
        .bind(owner)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.into_iter().map(row_collection).collect()
    }
}

impl PgBookCollections {
    /// At most 12 explicitly public collections and two representative books
    /// each. Absent/revoked sessions see BASIC only; no private fallback.
    pub async fn public_profile_cards(
        &self,
        owner: i64,
        digest: Option<&[u8; 32]>,
    ) -> Result<Vec<ProfileCollectionCard>, CollectionError> {
        if owner <= 0 {
            return Err(CollectionError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '750ms'")
            .execute(&mut *tx)
            .await?;
        let rows = sqlx::query(
            "WITH selected AS MATERIALIZED (
                 SELECT c.id,c.title FROM social_book_collections c
                 JOIN users u ON u.id=c.owner_user_id AND u.account_state='active'
                 WHERE c.owner_user_id=$1 AND c.visibility='public' AND c.deleted_at IS NULL
                 ORDER BY c.id DESC LIMIT 12
             ), viewer AS MATERIALIZED (
                 SELECT u.id,u.adult_enabled FROM sessions s
                 JOIN users u ON u.id=s.user_id AND u.account_state='active'
                 WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
             )
             SELECT c.id,c.title,visible.visible_books,
                    COALESCE(visible.book_ids,ARRAY[]::bigint[]) AS book_ids,
                    ratings.rating_count,ratings.average_rating
             FROM selected c LEFT JOIN viewer v ON TRUE
             CROSS JOIN LATERAL (
                 SELECT count(*)::bigint AS visible_books,
                        (array_agg(b.id ORDER BY i.added_at DESC,b.id DESC))[1:2] AS book_ids
                 FROM social_book_collection_items i JOIN books b ON b.id=i.book_id
                 WHERE i.collection_id=c.id AND b.visibility='public'
                   AND b.visibility_status='active'
                   AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                   AND NOT b.is_deleted AND NOT b.admin_hold
                   AND (b.access_level='basic' OR (b.access_level='adult' AND v.adult_enabled)
                        OR (b.access_level='pro_adult' AND EXISTS (
                            SELECT 1 FROM user_level_grants g WHERE g.user_id=v.id
                              AND g.level='pro_adult' AND g.is_active)))
             ) visible
             CROSS JOIN LATERAL (
                 SELECT count(*)::bigint AS rating_count,avg(r.score::float8) AS average_rating
                 FROM social_book_collection_ratings r WHERE r.collection_id=c.id
             ) ratings
             ORDER BY c.id DESC",
        )
        .bind(owner)
        .bind(digest.map(|value| value.as_slice()))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.into_iter()
            .map(|r| {
                Ok(ProfileCollectionCard {
                    id: r.try_get("id")?,
                    title: r.try_get("title")?,
                    visible_books: r.try_get("visible_books")?,
                    book_ids: r.try_get("book_ids")?,
                    rating_count: r.try_get("rating_count")?,
                    average_rating: r.try_get("average_rating")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(CollectionError::from)
    }
}

/// A bounded collection catalogue card; only viewer-visible books are counted,
/// and only verified, publicly served basic covers are returned.
#[derive(Debug)]
pub struct CollectionIndexCard {
    pub collection: BookCollection,
    pub visible_books: i64,
    pub cover_book_ids: Vec<i64>,
}

impl PgBookCollections {
    pub async fn list_for_index(
        &self,
        viewer: Option<i64>,
        mine: bool,
        search: &str,
        before: Option<i64>,
    ) -> Result<Vec<CollectionIndexCard>, CollectionError> {
        if search.chars().count() > 160
            || search.contains('\0')
            || before.is_some_and(|id| id <= 0)
            || (mine && viewer.is_none())
        {
            return Err(CollectionError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '750ms'")
            .execute(&mut *tx)
            .await?;
        let rows = sqlx::query(
            "WITH page AS MATERIALIZED (
                 SELECT c.id,c.owner_user_id,c.title,c.description,c.visibility,c.revision
                 FROM social_book_collections c
                 LEFT JOIN users viewer ON viewer.id=$1 AND viewer.account_state='active'
                 WHERE c.deleted_at IS NULL
                   AND (c.visibility='public' OR c.owner_user_id=viewer.id)
                   AND (NOT $2::boolean OR c.owner_user_id=viewer.id)
                   AND ($3='' OR strpos(lower(c.title),lower($3))>0)
                   AND ($4::bigint IS NULL OR c.id<$4)
                 ORDER BY c.id DESC LIMIT 51
             )
             SELECT p.*,preview.visible_books,preview.cover_book_ids
             FROM page p
             LEFT JOIN users viewer ON viewer.id=$1 AND viewer.account_state='active'
             CROSS JOIN LATERAL (
                 SELECT count(*)::bigint AS visible_books,
                        (COALESCE(array_agg(b.id ORDER BY b.id DESC) FILTER (
                            WHERE b.access_level='basic' AND EXISTS (
                                SELECT 1 FROM book_cover_slots s
                                JOIN cover_variant_jobs j ON j.id=s.job_id AND j.book_id=b.id
                                JOIN cover_variants v ON v.job_id=j.id AND v.variant_name='card'
                                WHERE s.book_id=b.id AND NOT s.is_withdrawn
                                  AND b.owner_user_id=j.actor_user_id AND j.status='done'
                            )
                        ),ARRAY[]::bigint[]))[1:4] AS cover_book_ids
                 FROM social_book_collection_items i
                 JOIN books b ON b.id=i.book_id
                 WHERE i.collection_id=p.id
                   AND b.visibility='public' AND b.visibility_status='active'
                   AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                   AND NOT b.is_deleted AND NOT b.admin_hold
                   AND (b.access_level='basic'
                        OR (b.access_level='adult' AND viewer.adult_enabled)
                        OR (b.access_level='pro_adult' AND EXISTS (
                            SELECT 1 FROM user_level_grants g WHERE g.user_id=viewer.id
                              AND g.level='pro_adult' AND g.is_active
                        )))
             ) preview
             ORDER BY p.id DESC",
        )
        .bind(viewer.unwrap_or(0))
        .bind(mine)
        .bind(search)
        .bind(before)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.into_iter()
            .map(|row| {
                let visible_books = row.try_get("visible_books")?;
                let cover_book_ids = row.try_get("cover_book_ids")?;
                Ok(CollectionIndexCard {
                    collection: row_collection(row)?,
                    visible_books,
                    cover_book_ids,
                })
            })
            .collect()
    }
}
