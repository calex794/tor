//! Read one numeric snapshot; titles and receipts are hydrated live.
use super::{limits, model::Book, ranked::RankedIndex};
use crate::domain::editorial::EditorialError;
use sqlx::PgPool;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Token(pub i64, pub i64, pub i64);

impl Token {
    pub(super) fn permits(self, revision: i64, stamp: i64) -> bool {
        self.0 == revision && self.1 <= stamp && stamp < self.2
    }
}

pub(super) struct Generation {
    pub token: Token,
    pub books: Vec<Book>,
    pub index: RankedIndex,
}

type SourceRow = (i64, i64, i32, bool, Option<i64>);

pub(super) async fn load(pool: &PgPool) -> Result<Generation, EditorialError> {
    let started = Instant::now();
    let mut tx = pool.begin().await?;
    limits(&mut tx, true).await?;
    // Only the detached full-catalogue capture gets a separate budget.
    // Request authorization/hydration and fallback keep their old limits.
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    let (revision, lower, upper) = sqlx::query_as::<_, (i64, i64, i64)>(include_str!("token.sql"))
        .fetch_one(&mut *tx)
        .await?;
    let rows = sqlx::query_as::<_, SourceRow>(include_str!("snapshot.sql"))
        .fetch_all(&mut *tx)
        .await
        .map_err(|error| {
            eprintln!(
                "HOME_RANK_CAPTURE_ERROR sqlstate={} elapsed_us={}",
                error
                    .as_database_error()
                    .and_then(|db| db.code())
                    .as_deref()
                    .unwrap_or("non_sql"),
                started.elapsed().as_micros()
            );
            error
        })?;
    tx.commit().await?;
    eprintln!(
        "HOME_RANK_CAPTURE_OK rows={} elapsed_us={}",
        rows.len(),
        started.elapsed().as_micros()
    );
    if rows.len() > 1_001_000 || revision <= 0 || lower >= upper {
        return Err(EditorialError::Unavailable);
    }
    tokio::task::spawn_blocking(move || {
        let books = rows
            .into_iter()
            .map(|(id, created, tier, public, campaign)| {
                if id <= 0
                    || created < 0
                    || !(0..=3).contains(&tier)
                    || campaign.is_some_and(|id| id <= 0)
                {
                    return Err(EditorialError::Unavailable);
                }
                Ok(Book {
                    id: id as u64,
                    created: created as u64,
                    campaign: campaign.unwrap_or(0) as u64,
                    tier: tier as u8,
                    public,
                    audience: 0,
                    pending_deletion: false,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if !books.windows(2).all(|pair| pair[0].id < pair[1].id) {
            return Err(EditorialError::Unavailable);
        }
        let index = RankedIndex::build(&books);
        let bytes = index.bytes() + books.capacity() * std::mem::size_of::<Book>();
        if bytes > 64 * 1024 * 1024 {
            return Err(EditorialError::Unavailable);
        }
        Ok(Generation {
            token: Token(revision, lower, upper),
            books,
            index,
        })
    })
    .await
    .map_err(|_| EditorialError::Unavailable)?
}
