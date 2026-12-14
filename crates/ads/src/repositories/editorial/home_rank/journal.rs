//! Bounded journal read in the same repeatable-read snapshot as the token.
use super::{
    compact::topics::{Builder, ByBook},
    model::Book,
    snapshot::{decode, SourceRow, Token},
};
use crate::domain::editorial::EditorialError;
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

const MAX_KEYS: usize = 1024;
#[derive(Default)]
pub(super) struct Edits {
    pub books: Vec<(u64, Option<Book>)>,
    pub before: ByBook,
    pub after: ByBook,
}

type LabelsRow = (i64, Vec<String>, Vec<String>, Vec<String>);

// Page by primary key inside the same RR transaction. Discard strings after
// interning instead of retaining a million sets of duplicate label arrays.
pub(super) async fn full_topics(
    tx: &mut Transaction<'_, Postgres>,
    rows: &[SourceRow],
    budget: usize,
) -> Result<Builder, EditorialError> {
    let mut builder = Builder::default();
    let mut cursor = 0_i64;
    let mut source = rows.iter().copied().peekable();
    loop {
        let page:Vec<LabelsRow>=sqlx::query_as(
            "SELECT id,genres,tags,fandoms FROM public.books
             WHERE id>$1 AND (cardinality(genres)>0 OR cardinality(tags)>0 OR cardinality(fandoms)>0)
             ORDER BY id LIMIT 8192")
           .bind(cursor).fetch_all(&mut **tx).await?;
        let done = page.len() < 8192;
        for (id, genres, tags, fandoms) in page {
            if id <= cursor {
                return Err(EditorialError::Unavailable);
            }
            cursor = id;
            while source.peek().is_some_and(|row| row.0 < id) {
                source.next();
            }
            let row = source
                .next()
                .filter(|row| row.0 == id)
                .ok_or(EditorialError::Unavailable)?;
            builder
                .push(decode(row)?, [genres, tags, fandoms], budget)
                .ok_or(EditorialError::Unavailable)?;
        }
        if done {
            return Ok(builder);
        }
    }
}

fn by_book(rows: Vec<LabelsRow>) -> ByBook {
    rows.into_iter()
        .map(|(id, g, t, f)| (id as u64, [g, t, f]))
        .collect()
}

pub(super) async fn keys(
    tx: &mut Transaction<'_, Postgres>,
    old: Token,
    now: Token,
) -> Result<Option<Vec<i64>>, EditorialError> {
    if !old.permits(old.0, now.1) || old.0 > now.0 {
        return Ok(None);
    }
    let floor: i64 =
        sqlx::query_scalar("SELECT floor_revision FROM public.home_rank_retention WHERE singleton")
            .fetch_one(&mut **tx)
            .await?;
    if floor <= 0 || floor > now.0 {
        return Err(EditorialError::Unavailable);
    }
    if old.0 < floor {
        return Ok(None);
    }
    let (seen, barrier): (i64, bool) = sqlx::query_as(
        "SELECT count(DISTINCT revision),coalesce(bool_or(book_id=0),false)
         FROM public.home_rank_delta WHERE revision>$1 AND revision<=$2",
    )
    .bind(old.0)
    .bind(now.0)
    .fetch_one(&mut **tx)
    .await?;
    if barrier || seen != now.0 - old.0 {
        return Ok(None);
    }
    let keys: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT book_id FROM public.home_rank_delta
         WHERE revision>$1 AND revision<=$2 AND book_id>0
         ORDER BY book_id LIMIT 1025",
    )
    .bind(old.0)
    .bind(now.0)
    .fetch_all(&mut **tx)
    .await?;
    if keys.len() > MAX_KEYS {
        return Ok(None);
    }
    if keys.iter().any(|&id| id <= 0) || !keys.windows(2).all(|p| p[0] < p[1]) {
        return Err(EditorialError::Unavailable);
    }
    Ok(Some(keys))
}

pub(super) async fn changed(
    tx: &mut Transaction<'_, Postgres>,
    keys: &[i64],
    old: Token,
    now: Token,
) -> Result<Edits, EditorialError> {
    if keys.is_empty() {
        return Ok(Edits::default());
    }
    let rows: Vec<SourceRow> = sqlx::query_as(include_str!("delta.sql"))
        .bind(keys)
        .fetch_all(&mut **tx)
        .await?;
    if rows.len() > keys.len() {
        return Err(EditorialError::Unavailable);
    }
    let mut found = BTreeMap::new();
    for row in rows {
        let book = decode(row)?;
        if keys.binary_search(&(book.id as i64)).is_err() || found.insert(book.id, book).is_some() {
            return Err(EditorialError::Unavailable);
        }
    }
    // A changed key absent in the source is a delete, not a stale record.
    let books = keys
        .iter()
        .map(|&id| (id as u64, found.remove(&(id as u64))))
        .collect();
    // Multiple committed edits to one ID collapse to its earliest preimage
    // and its final state, even across delete/reinsert or campaign changes.
    let before = by_book(
        sqlx::query_as(
            "SELECT DISTINCT ON (book_id) book_id,old_genres,old_tags,old_fandoms
         FROM public.home_rank_delta WHERE revision>$1 AND revision<=$2
           AND book_id=ANY($3::bigint[]) AND old_genres IS NOT NULL ORDER BY book_id,revision",
        )
        .bind(old.0)
        .bind(now.0)
        .bind(keys)
        .fetch_all(&mut **tx)
        .await?,
    );
    let after = by_book(
        sqlx::query_as(
            "SELECT id,genres,tags,fandoms FROM public.books WHERE id=ANY($1::bigint[])",
        )
        .bind(keys)
        .fetch_all(&mut **tx)
        .await?,
    );
    Ok(Edits {
        books,
        before,
        after,
    })
}
