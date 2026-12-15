//! Read one numeric and thematic snapshot or an exact bounded delta; hydrate live.
mod timing;

use super::compact::topics::{Builder, TopicIndex};
use super::{compact::TieredIndex, journal, limits, model::Book};
use crate::domain::editorial::EditorialError;
use sqlx::{PgPool, Postgres, Transaction};
use std::sync::Arc;

const MAX_SOURCE: usize = 1_001_000;
const MAX_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Token(pub i64, pub i64, pub i64);

impl Token {
    pub(super) fn permits(self, revision: i64, stamp: i64) -> bool {
        self.0 == revision && self.1 <= stamp && stamp < self.2
    }
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Full,
    Delta(usize),
}

pub(super) struct Generation {
    pub token: Token,
    pub index: Arc<TieredIndex>,
    pub topics: Arc<TopicIndex>,
    #[cfg(test)]
    pub(super) kind: Kind,
}

pub(super) type SourceRow = (i64, i64, i32, bool, Option<i64>);

pub(super) fn decode(row: SourceRow) -> Result<Book, EditorialError> {
    let (id, created, tier, public, campaign) = row;
    if id <= 0 || created < 0 || !(0..=3).contains(&tier) || campaign.is_some_and(|id| id <= 0) {
        return Err(EditorialError::Unavailable);
    }
    Ok(Book {
        id: id as u64,
        created: created as u64,
        tier: tier as u8,
        campaign: campaign.unwrap_or(0) as u64,
        audience: 0,
        public,
        pending_deletion: false,
    })
}

enum Capture {
    Full(Vec<SourceRow>, Builder),
    Delta(journal::Edits),
}

async fn capture(
    tx: &mut Transaction<'_, Postgres>,
    base: Option<&Generation>,
) -> Result<(Token, Capture), EditorialError> {
    let (revision, lower, upper) = sqlx::query_as::<_, (i64, i64, i64)>(include_str!("token.sql"))
        .fetch_one(&mut **tx)
        .await?;
    if revision <= 0 || lower >= upper {
        return Err(EditorialError::Unavailable);
    }
    let token = Token(revision, lower, upper);
    if let Some(base) = base
        && let Some(keys) = journal::keys(tx, base.token, token).await?
    {
        return Ok((
            token,
            Capture::Delta(journal::changed(tx, &keys, base.token, token).await?),
        ));
    }
    let rows: Vec<SourceRow> = sqlx::query_as(include_str!("snapshot.sql"))
        .fetch_all(&mut **tx)
        .await?;
    if rows.len() > MAX_SOURCE {
        return Err(EditorialError::Unavailable);
    }
    let topics = journal::full_topics(tx, &rows, MAX_BYTES).await?;
    Ok((token, Capture::Full(rows, topics)))
}

// Enforced on each complete generation, including a delta that shares blocks.
// Retention is independently bounded by Cache. This is not a process RSS cap.
fn within_budget(rows: usize, bytes: usize) -> bool {
    rows <= MAX_SOURCE && bytes <= MAX_BYTES
}

fn checked(
    index: Arc<TieredIndex>,
    topics: Arc<TopicIndex>,
    token: Token,
    #[cfg(test)] kind: Kind,
) -> Result<Generation, EditorialError> {
    if !within_budget(index.len(), index.bytes().saturating_add(topics.bytes())) {
        return Err(EditorialError::Unavailable);
    }
    Ok(Generation {
        token,
        index,
        topics,
        #[cfg(test)]
        kind,
    })
}

fn build_full(
    token: Token,
    rows: Vec<SourceRow>,
    topics: Builder,
) -> Result<Generation, EditorialError> {
    let books = rows
        .into_iter()
        .map(decode)
        .collect::<Result<Vec<_>, _>>()?;
    if !books.windows(2).all(|p| p[0].id < p[1].id) {
        return Err(EditorialError::Unavailable);
    }
    checked(
        Arc::new(TieredIndex::build(&books)),
        Arc::new(topics.finish()),
        token,
        #[cfg(test)]
        Kind::Full,
    )
}

fn apply_delta(
    token: Token,
    base: &Generation,
    edits: journal::Edits,
) -> Result<Generation, EditorialError> {
    let topics = base
        .topics
        .apply(&base.index, &edits.books, &edits.before, &edits.after)
        .ok_or(EditorialError::Unavailable)?;
    let edits = edits.books;
    let removed = edits
        .iter()
        .filter(|(id, _)| base.index.book(*id).is_some())
        .count();
    let added = edits.iter().filter(|(_, row)| row.is_some()).count();
    let count = base
        .index
        .len()
        .checked_sub(removed)
        .and_then(|n| n.checked_add(added))
        .ok_or(EditorialError::Unavailable)?;
    if count > MAX_SOURCE {
        return Err(EditorialError::Unavailable);
    }
    #[cfg(test)]
    let kind = Kind::Delta(edits.len());
    let index = if edits.is_empty() {
        base.index.clone()
    } else {
        Arc::new(base.index.apply(&edits))
    };
    if index.len() != count {
        return Err(EditorialError::Unavailable);
    }
    checked(
        index,
        topics,
        token,
        #[cfg(test)]
        kind,
    )
}

pub(super) async fn refresh(
    pool: &PgPool,
    base: Option<Arc<Generation>>,
) -> Result<Generation, EditorialError> {
    let mut timing = timing::Timing::new();
    let mut tx = pool.begin().await?;
    timing.checked_out();
    limits(&mut tx, true).await?;
    // Only the detached background capture has this larger statement
    // budget. The request authority/hydration and original SQL keep 750ms.
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    timing.configured();
    let (token, source) = capture(&mut tx, base.as_deref()).await?;
    match &source {
        Capture::Full(rows, _) => timing.captured("full", rows.len()),
        Capture::Delta(edits) => timing.captured("delta", edits.books.len()),
    }
    tx.commit().await?;
    timing.committed();
    // No DB checkout or state lock during CPU work. The singleflight task
    // retains the refresh permit until this job and publication complete.
    let result = tokio::task::spawn_blocking(move || match source {
        Capture::Full(rows, topics) => build_full(token, rows, topics),
        Capture::Delta(edits) => apply_delta(
            token,
            base.as_deref().ok_or(EditorialError::Unavailable)?,
            edits,
        ),
    })
    .await
    .map_err(|_| EditorialError::Unavailable)?;
    timing.built(result.is_ok());
    result
}

#[test]
fn generation_admission_checks_row_and_byte_limits_independently() {
    const MIB: usize = 1024 * 1024;
    assert!(within_budget(1_001_000, 128 * MIB));
    assert!(!within_budget(1_001_001, 64 * MIB));
    assert!(!within_budget(1_000_000, 128 * MIB + 1));
}
