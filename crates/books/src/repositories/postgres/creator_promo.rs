//! S020. Author-owned selection only. Public eligibility is always checked by REC.
use super::PgAuthoring;
use crate::services::authoring::AuthorError;

pub struct CreatorPromo {
    pub revision: i64,
    pub enabled: bool,
    pub mode: String,
    pub choices: Vec<(i64, String, bool)>,
}

fn unavailable(_: sqlx::Error) -> AuthorError {
    AuthorError::Unavailable
}

impl PgAuthoring {
    pub async fn creator_promo(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<Option<CreatorPromo>, AuthorError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let current: Option<(i64, bool, String)> = sqlx::query_as(
            "SELECT COALESCE(p.revision,0),COALESCE(p.enabled,TRUE),COALESCE(p.mode,'popular')
             FROM books b JOIN book_members m ON m.book_id=b.id AND m.user_id=b.owner_user_id
             LEFT JOIN book_creator_promo p ON p.book_id=b.id AND p.owner_id=b.owner_user_id
             WHERE b.id=$1 AND b.owner_user_id=$2 AND m.is_active AND m.role='owner'
               AND NOT b.is_deleted AND NOT b.admin_hold AND b.lifecycle_status<>'ordinary_deleted'
             FOR SHARE OF b,m",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        let Some((revision, enabled, mode)) = current else {
            return Ok(None);
        };
        let choices = sqlx::query_as(
            "SELECT b.id,b.title,p.target_id IS NOT NULL
             FROM books b JOIN book_members m ON m.book_id=b.id AND m.user_id=b.owner_user_id
             LEFT JOIN book_creator_promo_pool p ON p.book_id=$1 AND p.target_id=b.id
               AND $3::bigint>0
             WHERE b.id<>$1 AND b.owner_user_id=$2 AND m.is_active AND m.role='owner'
               AND NOT b.is_deleted AND NOT b.admin_hold AND b.visibility='public'
               AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('ordinary_deleted','pending_deletion')
             ORDER BY b.id DESC",
        )
        .bind(book)
        .bind(actor)
        .bind(revision)
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(Some(CreatorPromo {
            revision,
            enabled,
            mode,
            choices,
        }))
    }

    pub async fn save_creator_promo(
        &self,
        actor: i64,
        book: i64,
        revision: i64,
        enabled: bool,
        mode: &str,
        selected: &[i64],
    ) -> Result<(), AuthorError> {
        if actor <= 0
            || book <= 0
            || revision < 0
            || !matches!(mode, "popular" | "new" | "random" | "pool")
            || selected.iter().any(|id| *id <= 0 || *id == book)
        {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT b.owner_user_id FROM books b JOIN book_members m
               ON m.book_id=b.id AND m.user_id=b.owner_user_id
             WHERE b.id=$1 AND b.owner_user_id=$2 AND m.is_active AND m.role='owner'
               AND NOT b.is_deleted AND NOT b.admin_hold AND b.lifecycle_status<>'ordinary_deleted'
             FOR UPDATE OF b",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        owner.ok_or(AuthorError::Missing)?;
        let current: Option<(i64, i64)> = sqlx::query_as(
            "SELECT owner_id,revision FROM book_creator_promo WHERE book_id=$1 FOR UPDATE",
        )
        .bind(book)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if current.filter(|r| r.0 == actor).map_or(0, |r| r.1) != revision {
            return Err(AuthorError::Conflict);
        }
        sqlx::query(
            "INSERT INTO book_creator_promo(book_id,owner_id,revision,enabled,mode)
             VALUES($1,$2,1,$3,$4)
             ON CONFLICT(book_id) DO UPDATE SET revision=book_creator_promo.revision+1,
               owner_id=$2,enabled=$3,mode=$4",
        )
        .bind(book)
        .bind(actor)
        .bind(enabled)
        .bind(mode)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        // Do not discard an existing selection during a temporary restriction.
        sqlx::query(
            "DELETE FROM book_creator_promo_pool p USING books b
             WHERE p.book_id=$1 AND p.target_id=b.id AND
               ($3 OR b.owner_user_id IS DISTINCT FROM $2 OR
                (b.visibility='public' AND b.visibility_status='active'
                 AND NOT b.admin_hold AND NOT b.is_deleted
                 AND b.lifecycle_status NOT IN ('ordinary_deleted','pending_deletion')
                 AND NOT (b.id=ANY($4::bigint[]))))",
        )
        .bind(book)
        .bind(actor)
        .bind(revision == 0)
        .bind(selected)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        let count = sqlx::query(
            "INSERT INTO book_creator_promo_pool(book_id,target_id)
             SELECT $1,b.id FROM books b JOIN book_members m
               ON m.book_id=b.id AND m.user_id=b.owner_user_id
             WHERE b.id=ANY($3::bigint[]) AND b.owner_user_id=$2 AND m.is_active AND m.role='owner'
               AND b.visibility='public' AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('ordinary_deleted','pending_deletion')
             ON CONFLICT(book_id,target_id) DO UPDATE SET target_id=EXCLUDED.target_id",
        )
        .bind(book)
        .bind(actor)
        .bind(selected)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?
        .rows_affected();
        if count != selected.len() as u64 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(unavailable)
    }
}
