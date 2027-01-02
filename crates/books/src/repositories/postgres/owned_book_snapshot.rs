//! B-02/H-04: freeze ordered IDs, then hydrate bounded pages with live ACL.
use super::{
    owned_book_pages::{chapter_facts, decode_row, owner_scope, owner_state},
    PgAuthoring,
};
use crate::services::{
    authoring::AuthorError,
    owned_book_list::{OwnedBookListRow, OwnedBookListSpec, OwnedBookSort, MAX_OWNER_SNAPSHOT_IDS},
};

macro_rules! chapter_join {
    () => {
        concat!("CROSS JOIN LATERAL (", chapter_facts!(), ") c")
    };
}

macro_rules! owner_order_sql {
    ($join:expr, $order:literal, $direction:literal) => {
        concat!(
            "WITH candidates AS (
                SELECT b.id,b.title,b.created_at,",
            owner_state!(),
            " AS state FROM books b WHERE ",
            owner_scope!(),
            " AND ($2::text='' OR
                    CASE WHEN $2 ~ '^[0-9]+$' THEN b.id::text=$2 ELSE
                        position(lower($2) in lower(b.title))>0 OR
                        position(lower($2) in lower(b.original_title))>0 OR
                        EXISTS (SELECT 1 FROM unnest(b.alt_titles) AS alt(value)
                            WHERE position(lower($2) in lower(alt.value))>0)
                    END)
                AND ($5::text='all' OR b.project_status=$5)
                AND ($6::text='all' OR b.catalog_section=$6)
                AND ($7::text='all' OR
                    ($7='enabled')=EXISTS (
                        SELECT 1 FROM book_delayed_publication_settings s
                        WHERE s.book_id=b.id AND s.enabled
                    ))
                AND ($8::bigint IS NULL OR
                    ($8=0 AND NOT EXISTS (
                        SELECT 1 FROM translation_team_books link
                        WHERE link.book_id=b.id AND link.is_active
                    )) OR ($8>0 AND EXISTS (
                        SELECT 1 FROM translation_team_books link
                        WHERE link.book_id=b.id AND link.is_active AND link.team_id=$8
                    )))
             )
             SELECT b.id FROM candidates b ",
            $join,
            " WHERE ($3::text='all' OR b.state=$3) ORDER BY ",
            $order,
            " ",
            $direction,
            " NULLS LAST,b.id ",
            $direction,
            " LIMIT $4"
        )
    };
}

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
            .and_then(|base| {
                base.with_metadata_filters(
                    Some(&spec.translation),
                    Some(&spec.category),
                    Some(&spec.schedule),
                )
            })
            .and_then(|base| base.with_team_filter(Some(&spec.team_filter())))
            .and_then(|base| base.with_reserve_filter(Some(&spec.reserve)))
            .as_ref()
                != Some(spec)
        {
            return Err(AuthorError::Invalid);
        }
        // Each sort resolves to a static SQL literal. User input is bound,
        // never interpolated into a column expression or direction.
        let sql = match (spec.sort, spec.descending) {
            (OwnedBookSort::Registered, false) => owner_order_sql!("", "b.created_at", "ASC"),
            (OwnedBookSort::Registered, true) => owner_order_sql!("", "b.created_at", "DESC"),
            (OwnedBookSort::Title, false) => owner_order_sql!("", "lower(b.title)", "ASC"),
            (OwnedBookSort::Title, true) => owner_order_sql!("", "lower(b.title)", "DESC"),
            (OwnedBookSort::Chapters, false) => {
                owner_order_sql!(chapter_join!(), "c.chapter_count", "ASC")
            }
            (OwnedBookSort::Chapters, true) => {
                owner_order_sql!(chapter_join!(), "c.chapter_count", "DESC")
            }
            (OwnedBookSort::Release, false) => {
                owner_order_sql!(chapter_join!(), "c.last_release", "ASC")
            }
            (OwnedBookSort::Release, true) => {
                owner_order_sql!(chapter_join!(), "c.last_release", "DESC")
            }
            // Cross-domain ranking is composed in web before snapshot insert.
            _ => return Err(AuthorError::Invalid),
        };
        let mut tx = self
            .pool
            .begin_with("BEGIN READ ONLY")
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query(
            "SELECT set_config('statement_timeout','2s',true),
                    set_config('lock_timeout','100ms',true),
                    set_config('transaction_timeout','2500ms',true)",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let ids = sqlx::query_scalar::<_, i64>(sql)
            .bind(actor)
            .bind(&spec.search)
            .bind(&spec.filter)
            .bind((MAX_OWNER_SNAPSHOT_IDS + 1) as i64)
            .bind(&spec.translation)
            .bind(&spec.category)
            .bind(&spec.schedule)
            .bind(spec.team)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(ids)
    }

    /// Only teams with a current association to one of this actor's books.
    /// No private team roster or unrelated team names are exposed.
    pub async fn owned_book_filter_teams(
        &self,
        actor: i64,
    ) -> Result<Vec<(i64, String)>, AuthorError> {
        if actor <= 0 {
            return Err(AuthorError::Forbidden);
        }
        let mut tx = self
            .pool
            .begin_with("BEGIN READ ONLY")
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query(
            "SELECT set_config('statement_timeout','750ms',true),
                    set_config('lock_timeout','75ms',true),
                    set_config('transaction_timeout','1s',true)",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let rows = sqlx::query_as::<_, (i64, String)>(concat!(
            "SELECT t.id,t.name FROM translation_teams t
             WHERE EXISTS (
                 SELECT 1 FROM translation_team_books link
                 JOIN books b ON b.id=link.book_id
                 WHERE link.team_id=t.id AND link.is_active AND ",
            owner_scope!(),
            ") ORDER BY lower(t.name),t.id LIMIT $2"
        ))
        .bind(actor)
        .bind((MAX_OWNER_SNAPSHOT_IDS + 1) as i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        if rows.len() > MAX_OWNER_SNAPSHOT_IDS {
            return Err(AuthorError::Unavailable);
        }
        Ok(rows)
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
            .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query(
            "SELECT set_config('statement_timeout','750ms',true),
                    set_config('lock_timeout','75ms',true),
                    set_config('transaction_timeout','850ms',true)",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let count = sqlx::query_scalar::<_, i64>(concat!(
            "SELECT count(*) FROM books b WHERE ",
            owner_scope!(),
            " AND b.id=ANY($2::BIGINT[])"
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
        let sql = concat!(
            "SELECT b.id,b.title,",
            owner_state!(),
            " AS state,c.chapter_count,c.paid_count,
                    to_char(c.last_release AT TIME ZONE 'UTC','DD.MM.YYYY') AS last_release_date
             FROM unnest($2::BIGINT[]) WITH ORDINALITY AS wanted(id,ord)
             JOIN books b ON b.id=wanted.id
             CROSS JOIN LATERAL (",
            chapter_facts!(),
            ") c
             WHERE ",
            owner_scope!(),
            "
             ORDER BY wanted.ord",
        );
        let rows = sqlx::query(sql)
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
