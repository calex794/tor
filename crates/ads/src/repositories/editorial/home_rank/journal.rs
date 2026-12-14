//! Bounded journal read in the same repeatable-read snapshot as the token.
use super::{
    model::Book,
    snapshot::{decode, SourceRow, Token},
};
use crate::domain::editorial::EditorialError;
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

const MAX_KEYS: usize = 1024;
pub(super) type Edits = Vec<(u64, Option<Book>)>;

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
) -> Result<Edits, EditorialError> {
    if keys.is_empty() {
        return Ok(Vec::new());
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
    Ok(keys
        .iter()
        .map(|&id| (id as u64, found.remove(&(id as u64))))
        .collect())
}
