//! B-02/H-04: freeze ordered IDs, then hydrate bounded pages with live ACL.
use super::{
    owned_book_pages::{decode_row, CHAPTER_FACTS, OWNER_SCOPE, OWNER_STATE},
    PgAuthoring,
};
use crate::services::{
    authoring::AuthorError,
    owned_book_list::{OwnedBookListRow, OwnedBookListSpec, OwnedBookSort, MAX_OWNER_SNAPSHOT_IDS},
};

impl PgAuthoring {
    /// One bounded read; no chapters or financial data in the stored order.
    /// The caller must handle overflow explicitly, never truncate a snapshot.
    pub async fn list_owned_book_order(
        &self,
        actor: i64,
        spec: &OwnedBookListSpec,
    ) -> Result<Vec<i64>, AuthorError> {
        if actor <= 0
            || OwnedBookListSpec::new(
                Some(&spec.search),
                Some(&spec.filter),
                Some(spec.sort.as_str()),
                Some(if spec.descending { "desc" } else { "asc" }),
                Some(spec.page_size),
            )
            .as_ref()
                != Some(spec)
        {
            return Err(AuthorError::Invalid);
        }
        let order = match spec.sort {
            OwnedBookSort::Registered => "b.created_at",
            OwnedBookSort::Title => "lower(b.title)",
            OwnedBookSort::Chapters => "c.chapter_count",
            OwnedBookSort::Release => "c.last_release",
        };
        let direction = if spec.descending { "DESC" } else { "ASC" };
        // Aggregate only on an explicit chapter/release sort, not every request.
        let join = if matches!(spec.sort, OwnedBookSort::Chapters | OwnedBookSort::Release) {
            format!("CROSS JOIN LATERAL ({CHAPTER_FACTS}) c")
        } else {
            String::new()
        };
        let sql = format!(
            "WITH candidates AS (
                SELECT b.id,b.title,b.created_at,{OWNER_STATE} AS state
                FROM books b
                WHERE {OWNER_SCOPE} AND ($2::text='' OR
                    CASE WHEN $2 ~ '^[0-9]+$' THEN b.id::text=$2 ELSE
                        position(lower($2) in lower(b.title))>0 OR
                        position(lower($2) in lower(b.original_title))>0 OR
                        EXISTS (SELECT 1 FROM unnest(b.alt_titles) AS alt(value)
                            WHERE position(lower($2) in lower(alt.value))>0)
                    END)
             )
             SELECT b.id FROM candidates b {join}
             WHERE ($3::text='all' OR b.state=$3)
             ORDER BY {order} {direction} NULLS LAST,b.id {direction}
             LIMIT $4"
        );
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN READ ONLY; SET LOCAL statement_timeout='2s';
                 SET LOCAL lock_timeout='100ms'; SET LOCAL transaction_timeout='2500ms'",
            )
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let ids = sqlx::query_scalar::<_, i64>(&sql)
            .bind(actor)
            .bind(&spec.search)
            .bind(&spec.filter)
            .bind((MAX_OWNER_SNAPSHOT_IDS + 1) as i64)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(ids)
    }

    /// Check membership for the whole order, then read the current page in the
    /// same short read-only transaction. A lost permission invalidates the
    /// order, including its total count; no partial stale private projection.
    pub async fn hydrate_owned_book_order(
        &self,
        actor: i64,
        ids: &[i64],
        offset: usize,
        limit: usize,
    ) -> Result<Option<Vec<OwnedBookListRow>>, AuthorError> {
        if actor <= 0
            || ids.len() > MAX_OWNER_SNAPSHOT_IDS
            || !matches!(limit, 25 | 50 | 100)
            || (offset >= ids.len() && !(offset == 0 && ids.is_empty()))
            || offset % limit != 0
        {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                 SET LOCAL statement_timeout='750ms'; SET LOCAL lock_timeout='75ms';
                 SET LOCAL transaction_timeout='850ms'",
            )
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let count = sqlx::query_scalar::<_, i64>(&format!(
            "SELECT count(*) FROM books b WHERE {OWNER_SCOPE} AND b.id=ANY($2::BIGINT[])"
        ))
        .bind(actor)
        .bind(ids)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if count != ids.len() as i64 {
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(None);
        }
        let end = offset.saturating_add(limit).min(ids.len());
        let selected = &ids[offset..end];
        let sql = format!(
            "SELECT b.id,b.title,{OWNER_STATE} AS state,c.chapter_count,c.paid_count,
                    to_char(c.last_release AT TIME ZONE 'UTC','DD.MM.YYYY') AS last_release_date
             FROM unnest($2::BIGINT[]) WITH ORDINALITY AS wanted(id,ord)
             JOIN books b ON b.id=wanted.id
             CROSS JOIN LATERAL ({CHAPTER_FACTS}) c
             WHERE {OWNER_SCOPE}
             ORDER BY wanted.ord"
        );
        let rows = sqlx::query(&sql)
            .bind(actor)
            .bind(selected)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?
            .into_iter()
            .map(decode_row)
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        if rows.len() != selected.len() {
            return Ok(None);
        }
        Ok(Some(rows))
    }
}
