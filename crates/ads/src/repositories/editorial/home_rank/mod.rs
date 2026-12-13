//! CI-only runtime candidate source. The existing allocator is unchanged.
mod bitmap;
mod model;
mod ranked;
mod select;
mod snapshot;

use super::limits;
use crate::domain::editorial::{EditorialError, Viewer};
use snapshot::{Generation, Token};
use sqlx::{postgres::PgRow, PgPool, Row};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use tokio::sync::Mutex;

pub(super) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("GITHUB_REPOSITORY").as_deref() == Ok("calex794/tor")
            && std::env::var("GITHUB_HEAD_REF").as_deref() == Ok("i/tor-home-mixed-load-01")
            && std::env::var("DATABASE_URL").as_deref()
                == Ok("postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci")
            && std::env::var("TOR_CI_HOME_ORGANIC_VARIANT").as_deref() == Ok("m9b")
    })
}

fn hydrate_query() -> &'static str {
    static QUERY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    QUERY.get_or_init(|| {
        if enabled() {
            match std::env::var("TOR_CI_HOME_HYDRATE_VARIANT").as_deref() {
                Ok("h1") => return include_str!("hydrate_h1.sql"),
                Ok("h2") => return include_str!("hydrate_h2.sql"),
                _ => {}
            }
        }
        include_str!("hydrate.sql")
    })
}

#[derive(Default)]
struct State {
    current: Option<Arc<Generation>>,
    retired: Weak<Generation>,
}

#[derive(Clone, Default)]
pub(super) struct Cache {
    slot: Arc<Mutex<State>>,
}

type Authority = (i64, i64, bool, i32, i64, Vec<i64>);

impl Cache {
    pub(super) async fn rows(
        &self,
        pool: &PgPool,
        viewer: Option<&Viewer>,
    ) -> Result<Vec<PgRow>, EditorialError> {
        for _ in 0..4 {
            // Never reserve a database connection while waiting for a refresh.
            let generation = self.slot.lock().await.current.clone();
            let observed = generation.as_ref().map(|g| g.token);
            let mut tx = pool.begin().await?;
            limits(&mut tx, true).await?;
            let (revision, stamp, valid, level, bucket, hidden) =
                sqlx::query_as::<_, Authority>(include_str!("authority.sql"))
                    .bind(viewer.map(|v| v.user_id))
                    .bind(viewer.map(|v| v.session_digest.as_slice()))
                    .fetch_one(&mut *tx)
                    .await?;
            if !valid {
                tx.commit().await?;
                return Ok(Vec::new());
            }
            if let Some(generation) = generation
                && generation.token.permits(revision, stamp)
            {
                let expected = choose(&generation, level, bucket, &hidden)?;
                if expected.is_empty() {
                    tx.commit().await?;
                    return Ok(Vec::new());
                }
                let ids = expected.keys().copied().collect::<Vec<_>>();
                let rows = sqlx::query(hydrate_query())
                    .bind(viewer.map(|v| v.user_id))
                    .bind(viewer.map(|v| v.session_digest.as_slice()))
                    .bind(&ids)
                    .fetch_all(&mut *tx)
                    .await?;
                verify(&rows, expected)?;
                tx.commit().await?;
                return Ok(rows);
            }
            tx.commit().await?;
            self.refresh(pool, observed).await?;
        }
        Err(EditorialError::Unavailable)
    }

    async fn refresh(&self, pool: &PgPool, observed: Option<Token>) -> Result<(), EditorialError> {
        let mut slot = self.slot.clone().lock_owned().await;
        if slot.current.as_ref().map(|g| g.token) != observed {
            return Ok(());
        }
        // At most a current and a replacement generation may retain buffers.
        // If a reader still owns the older one, fail closed rather than build a third.
        if slot.retired.upgrade().is_some() {
            return Err(EditorialError::Unavailable);
        }
        let pool = pool.clone();
        // Keep ownership in the bounded refresh task if the HTTP caller times out.
        tokio::spawn(async move {
            let next = snapshot::load(&pool).await?;
            slot.retired = slot
                .current
                .take()
                .map_or_else(Weak::new, |old| Arc::downgrade(&old));
            slot.current = Some(Arc::new(next));
            Ok::<_, EditorialError>(())
        })
        .await
        .map_err(|_| EditorialError::Unavailable)?
    }
}

fn choose(
    generation: &Generation,
    level: i32,
    bucket: i64,
    hidden: &[i64],
) -> Result<BTreeMap<i64, Option<i64>>, EditorialError> {
    if !(0..=2).contains(&level) || bucket < 0 {
        return Err(EditorialError::Unavailable);
    }
    let hidden = hidden
        .iter()
        .filter_map(|&id| {
            let id = u64::try_from(id).ok()?;
            generation.books.binary_search_by_key(&id, |b| b.id).ok()
        })
        .collect();
    let viewer = model::Viewer {
        level: level as u8,
        valid: true,
        all_hidden: false,
        hidden,
        bucket: bucket as u64,
    };
    let chosen = generation.index.select(&generation.books, &viewer);
    let mut expected = BTreeMap::new();
    for index in chosen.editorial.into_iter().chain(chosen.organic) {
        let book = generation.books[index];
        let campaign = (book.campaign != 0).then_some(book.campaign as i64);
        if expected.insert(book.id as i64, campaign).is_some() {
            return Err(EditorialError::Unavailable);
        }
    }
    Ok(expected)
}

fn verify(rows: &[PgRow], mut expected: BTreeMap<i64, Option<i64>>) -> Result<(), EditorialError> {
    for row in rows {
        let id: i64 = row.try_get("book_id")?;
        let campaign: Option<i64> = row.try_get("campaign_id")?;
        if expected.remove(&id) != Some(campaign) {
            return Err(EditorialError::Unavailable);
        }
    }
    if !expected.is_empty() {
        return Err(EditorialError::Unavailable);
    }
    Ok(())
}
