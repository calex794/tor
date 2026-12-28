//! Two opt-in shelves share one deadline, one cover lookup and existing SSR authority.
mod admission;
pub(crate) use admission::{snapshot as pool_pressure, PoolPressure};

use crate::{cover_http, pages, AppState};
use axum::response::Html;
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio::time::Instant;
use tor_books::repositories::PgCatalog;
use tor_contracts::exposure::ObservationIssuer;
use tor_recommendations::repositories::{
    exposure::{HomeDiscoveryCache, PgExposure},
    PgRecommendations,
};
use tor_search::repositories::showcases::{
    CoReadCache, DayPopularityCache, HomeRankPeriod, HomeRanksCache,
};

use super::rank_panel::{self, Period, RankedCards};
use super::{active_reading, groups, visibility::Visibility};

const DAY: &str = r#"<div data-tor-home-block="day"></div>"#;
const DISCOVERY: &str = r#"<div data-tor-home-block="discovery"></div>"#;
const SELECT_BUDGET: Duration = Duration::from_millis(150);
const TOTAL_BUDGET: Duration = Duration::from_millis(200);

#[derive(Clone)]
pub(crate) struct OptionalHomeShelves {
    day: Option<DayPopularityCache>,
    week: Option<DayPopularityCache>,
    co_read: Option<CoReadCache>,
    discovery: Option<HomeDiscoveryCache>,
    ranks: Option<Arc<HomeRanksCache>>,
    rising: bool,
    active: Option<Arc<active_reading::Cache>>,
}

impl OptionalHomeShelves {
    /// Reuse the already configured, reader-independent daily rank cache.
    /// No new aggregate, feature flag or cache is created for the search panel.
    pub(crate) async fn search_popular(
        &self,
        digest: Option<[u8; 32]>,
    ) -> Vec<tor_search::SearchBook> {
        let Some(cache) = self.day.as_ref() else {
            return Vec::new();
        };
        tokio::time::timeout(SELECT_BUDGET, async {
            if let Some(ranks) = self
                .ranks
                .as_ref()
                .filter(|ranks| ranks.snapshot().is_some())
            {
                ranks.cards(HomeRankPeriod::Day, digest, 8).await
            } else {
                cache.cards(digest, 8).await
            }
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
    }
}

pub(crate) fn configured(catalog: Option<&PgCatalog>) -> OptionalHomeShelves {
    let day = catalog
        .filter(|_| std::env::var("TOR_DAY_POPULARITY_ENABLED").as_deref() == Ok("1"))
        .map(|catalog| DayPopularityCache::new(catalog.pool()));
    let discovery = catalog
        .filter(|_| std::env::var("TOR_HOME_DISCOVERY_ENABLED").as_deref() == Ok("1"))
        .map(|catalog| {
            HomeDiscoveryCache::new(crate::flow_exposure::configured_read_store(
                PgExposure::new(catalog.pool()),
            ))
        });
    let rising = std::env::var("TOR_RISING_SHELF_ENABLED").as_deref() == Ok("1");
    let ranks = catalog
        .filter(|_| day.is_some() || rising)
        .map(start_rank_refresh);
    let week = catalog
        .filter(|_| day.is_some())
        .map(|catalog| DayPopularityCache::weekly(catalog.pool()));
    let co_read = catalog
        .filter(|_| crate::product_defaults::enabled("TOR_RECOMMENDATIONS_ENABLED"))
        .map(|catalog| CoReadCache::new(catalog.pool()));
    OptionalHomeShelves {
        day,
        week,
        co_read,
        discovery,
        ranks,
        rising,
        active: active_reading::configured(catalog),
    }
}

// The router owns the cache. A weak worker stops when its last router is
// dropped, and the rank cache coalesces refresh calls and bounds DB work.
fn start_rank_refresh(catalog: &PgCatalog) -> Arc<HomeRanksCache> {
    let cache = Arc::new(HomeRanksCache::new(catalog.pool()));
    let weak = Arc::downgrade(&cache);
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        drop(runtime.spawn(async move {
            while let Some(cache) = weak.upgrade() {
                if cache.refresh().await.is_err() {
                    tracing::debug!("optional home rank refresh unavailable");
                }
                drop(cache);
                tokio::time::sleep(Duration::from_secs(300)).await;
            }
        }));
    }
    cache
}

async fn day_cards(
    state: &AppState,
    digest: Option<[u8; 32]>,
) -> Option<Vec<pages::PublicBookCard>> {
    let cache = state.optional_home_shelves.day.as_ref()?;
    let books = if let Some(ranks) = state
        .optional_home_shelves
        .ranks
        .as_ref()
        .filter(|ranks| ranks.snapshot().is_some())
    {
        ranks.cards(HomeRankPeriod::Day, digest, 24).await.ok()?
    } else {
        // Preserve the existing day shelf on cold or failed new generations.
        cache.cards(digest, 12).await.ok()?
    };
    Some(books.into_iter().map(super::card).collect())
}

/// Book detail uses the same generation as HOME; retain the bounded legacy
/// day/week caches only as a cold-generation fallback.
pub(crate) async fn book_rank_cards(
    state: &AppState,
    digest: Option<[u8; 32]>,
) -> (Option<pages::PublicBookCard>, Option<pages::PublicBookCard>) {
    let shelves = &state.optional_home_shelves;
    if shelves.day.is_none() {
        return (None, None);
    }
    if let Some(ranks) = shelves
        .ranks
        .as_ref()
        .filter(|ranks| ranks.snapshot().is_some())
    {
        let (day, week) = tokio::join!(
            ranks.cards(HomeRankPeriod::Day, digest, 1),
            ranks.cards(HomeRankPeriod::Week, digest, 1)
        );
        return (
            day.ok()
                .and_then(|books| books.into_iter().next())
                .map(super::card),
            week.ok()
                .and_then(|books| books.into_iter().next())
                .map(super::card),
        );
    }
    async fn first(
        cache: Option<&DayPopularityCache>,
        digest: Option<[u8; 32]>,
    ) -> Option<pages::PublicBookCard> {
        let books = cache?.cards(digest, 1).await.ok()?;
        books.into_iter().next().map(super::card)
    }
    tokio::join!(
        first(shelves.day.as_ref(), digest),
        first(shelves.week.as_ref(), digest)
    )
}

pub(crate) async fn co_read_cards(
    state: &AppState,
    digest: Option<[u8; 32]>,
    book: u64,
) -> Vec<pages::PublicBookCard> {
    let Some(cache) = state.optional_home_shelves.co_read.as_ref() else {
        return Vec::new();
    };
    cache
        .cards(digest, book)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(super::card)
        .collect()
}

async fn discovery_cards(
    state: &AppState,
    digest: Option<[u8; 32]>,
) -> Option<Vec<pages::PublicBookCard>> {
    let cache = state.optional_home_shelves.discovery.as_ref()?;
    let digest = digest?;
    let catalog = state.postgres.as_ref()?;
    let (accounts, _) = state.follow_control.as_ref()?.browser_context();
    let actor = accounts.session_actor(&digest).await.ok()??;
    let snapshot = cache.snapshot()?;
    let books = PgRecommendations::new(catalog.pool())
        .home_underexposed_cards(actor.actor.user_id.get(), &digest, &snapshot)
        .await
        .ok()?;
    Some(
        books
            .into_iter()
            .filter_map(|book| {
                Some(pages::PublicBookCard {
                    id: u64::try_from(book.book_id).ok()?,
                    title: book.title,
                    language: book.language,
                    author_name: (!book.author_name.is_empty()).then_some(book.author_name),
                    genres: book.genres,
                })
            })
            .collect(),
    )
}

async fn rank_cards(state: &AppState, digest: Option<[u8; 32]>, period: Period) -> RankedCards {
    let shelves = &state.optional_home_shelves;
    if shelves.day.is_none() {
        return Vec::new();
    }
    let Some(cache) = shelves.ranks.as_ref() else {
        return Vec::new();
    };
    cache
        .ranked_cards(period.rank(), digest, 12)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|(book, score)| (super::card(book), score))
        .collect()
}

async fn rising_cards(state: &AppState, digest: Option<[u8; 32]>) -> Vec<pages::PublicBookCard> {
    let shelves = &state.optional_home_shelves;
    if !shelves.rising {
        return Vec::new();
    }
    let Some(cache) = shelves.ranks.as_ref() else {
        return Vec::new();
    };
    cache
        .cards(HomeRankPeriod::Rising, digest, 24)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(super::card)
        .collect()
}

fn insert_shelves(
    html: Html<String>,
    day: &[pages::PublicBookCard],
    discovery: &[pages::PublicBookCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> Html<String> {
    let day = pages::day_popularity_section(day, covers, issuer);
    let discovery = pages::low_exposure_section(discovery, covers, issuer);
    let markup = html.0.replacen(
        DAY,
        &format!(r#"<div data-tor-home-block="day">{day}</div>"#),
        1,
    );
    Html(markup.replacen(
        DISCOVERY,
        &format!(r#"<div data-tor-home-block="discovery">{discovery}</div>"#),
        1,
    ))
}

pub(super) struct Selection {
    pub day: Vec<pages::PublicBookCard>,
    pub discovery: Vec<pages::PublicBookCard>,
    pub rank: RankedCards,
    pub rising: Vec<pages::PublicBookCard>,
    pub completed: Vec<pages::PublicBookCard>,
    pub active: RankedCards,
    groups: groups::Groups,
    period: Period,
    rank_ready: bool,
    selection_elapsed: Duration,
}

pub(super) async fn select(
    state: &AppState,
    digest: Option<[u8; 32]>,
    period: Period,
    visible: Visibility,
) -> Selection {
    let postgres = state.postgres.as_ref();
    if postgres.is_some_and(admission::skip_optional) {
        return Selection {
            day: Vec::new(),
            discovery: Vec::new(),
            rank: Vec::new(),
            rising: Vec::new(),
            completed: Vec::new(),
            active: Vec::new(),
            groups: groups::Groups::default(),
            period,
            rank_ready: false,
            selection_elapsed: Duration::ZERO,
        };
    }
    let day_enabled = state.optional_home_shelves.day.is_some() && visible.shows("day");
    let discovery_enabled = state.optional_home_shelves.discovery.is_some()
        && digest.is_some()
        && visible.shows("discovery");
    let started = Instant::now();
    // Independent optional reads may time out separately, but their deadlines
    // run concurrently. Neither delays the other by another full budget.
    let day = async {
        if day_enabled {
            tokio::time::timeout(SELECT_BUDGET, day_cards(state, digest))
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    };
    let discovery = async {
        if discovery_enabled {
            tokio::time::timeout(SELECT_BUDGET, discovery_cards(state, digest))
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    };
    let rank_ready = visible.shows("releases")
        && state.optional_home_shelves.day.is_some()
        && state
            .optional_home_shelves
            .ranks
            .as_ref()
            .and_then(|cache| cache.snapshot())
            .is_some_and(|snapshot| {
                [
                    HomeRankPeriod::Day,
                    HomeRankPeriod::Week,
                    HomeRankPeriod::Month,
                    HomeRankPeriod::RetainedHistory,
                ]
                .into_iter()
                .any(|period| !snapshot.entries(period).is_empty())
            });
    let rank = tokio::time::timeout(SELECT_BUDGET, async {
        if visible.shows("releases") {
            rank_cards(state, digest, period).await
        } else {
            Vec::new()
        }
    });
    let rising = tokio::time::timeout(SELECT_BUDGET, async {
        if visible.shows("rising") {
            rising_cards(state, digest).await
        } else {
            Vec::new()
        }
    });
    let extras = tokio::time::timeout(SELECT_BUDGET, groups::select(state, digest, visible));
    let completed = tokio::time::timeout(SELECT_BUDGET, async {
        if !visible.shows("completed") {
            return Vec::new();
        }
        let Some(catalog) = state.postgres.as_ref() else {
            return Vec::new();
        };
        tor_search::repositories::showcases::PgShowcases::new(catalog.pool())
            .with_session_digest(digest)
            .completed_public()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(super::card)
            .collect::<Vec<_>>()
    });
    let active = tokio::time::timeout(SELECT_BUDGET, async {
        if visible.shows("releases") {
            active_reading::cards(state, digest, state.optional_home_shelves.active.as_ref()).await
        } else {
            Vec::new()
        }
    });
    let (day, discovery, rank, rising, extras, completed, active) =
        tokio::join!(day, discovery, rank, rising, extras, completed, active);
    Selection {
        day,
        discovery,
        rank: rank.unwrap_or_default(),
        rising: rising.unwrap_or_default(),
        completed: completed.unwrap_or_default(),
        active: active.unwrap_or_default(),
        groups: extras.unwrap_or_default(),
        period,
        rank_ready,
        selection_elapsed: started.elapsed(),
    }
}

pub(super) async fn attach(
    state: &AppState,
    selection: Selection,
    html: Html<String>,
    issuer: Option<&dyn ObservationIssuer>,
) -> Html<String> {
    let Selection {
        day,
        discovery,
        rank,
        completed,
        active,
        groups,
        period,
        rank_ready,
        selection_elapsed,
        ..
    } = selection;
    if day.is_empty()
        && discovery.is_empty()
        && rank.is_empty()
        && !rank_ready
        && completed.is_empty()
        && active.is_empty()
        && groups.packages.is_empty()
        && groups.collections.is_empty()
    {
        return html;
    }
    // The shared allocator has already made these candidate IDs unique.
    let candidates = day
        .iter()
        .chain(&discovery)
        .chain(rank.iter().map(|(book, _)| book))
        .chain(&completed)
        .chain(active.iter().map(|(book, _)| book))
        .cloned()
        .collect::<Vec<_>>();
    let mut cover_ids = candidates.iter().map(|book| book.id).collect::<Vec<_>>();
    cover_ids.extend(groups.ids());
    cover_ids.sort_unstable();
    cover_ids.dedup();
    // Account only for optional work; unrelated editorial/base I/O runs
    // under its own deadline and must not consume the optional cover budget.
    let remaining_budget = TOTAL_BUDGET.saturating_sub(selection_elapsed);
    let started = Instant::now();
    let cover_budget = remaining_budget.min(Duration::from_millis(30));
    let cover_work = tokio::time::timeout(cover_budget, async {
        let Some(delivery) = state.covers.as_ref() else {
            return Ok(HashSet::new());
        };
        // Keep each repository batch within its existing 100-ID cap.
        let (first, rest) = cover_ids.split_at(cover_ids.len().min(100));
        let mut ids = delivery.available_card_ids(first).await?;
        if !rest.is_empty() {
            ids.extend(delivery.available_card_ids(rest).await?);
        }
        Ok::<_, tor_ingest::domain::cover::CoverError>(ids)
    });
    let rating_work = tokio::time::timeout(
        cover_budget,
        groups::package_ratings(state, &groups.packages),
    );
    let (covers, ratings) = tokio::join!(cover_work, rating_work);
    let covers = covers.ok().and_then(Result::ok).unwrap_or_default();
    let ratings = ratings.unwrap_or_default();
    let html = insert_shelves(html, &day, &discovery, &covers, issuer);
    let html = Html(html.0.replacen(
        rank_panel::MARKER,
        &rank_panel::render(
            period,
            &rank,
            &covers,
            issuer,
            rank_ready || !rank.is_empty(),
        ),
        1,
    ));
    let html = Html(
        html.0
            .replacen(
                "<!--HOME_PACKAGES-->",
                &groups::packages(&groups.packages, &covers, &ratings),
                1,
            )
            .replacen(
                "<!--HOME_COLLECTIONS-->",
                &groups::collections(&groups.collections, &covers),
                1,
            )
            .replacen(
                "<!--HOME_COMPLETED-->",
                &pages::completed_section(&completed, &covers, issuer),
                1,
            )
            .replacen(
                "<!--HOME_ACTIVE-->",
                &active_reading::render(&active, &covers, issuer),
                1,
            ),
    );
    let remaining = remaining_budget.saturating_sub(started.elapsed());
    if covers.is_empty() || remaining.is_zero() {
        return html;
    }
    let ids = cover_ids
        .into_iter()
        .filter(|id| covers.contains(id))
        .take(100)
        .collect::<Vec<_>>();
    match tokio::time::timeout(
        remaining,
        cover_http::opt_in_cdn_html(state.covers.as_ref(), Html(html.0.clone()), &ids),
    )
    .await
    {
        Ok(Ok((projected, _))) => projected,
        _ => html,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_or_empty_shelves_leave_the_base_page_unchanged() {
        let base = format!("<main>Base{DAY}{DISCOVERY}</main>");
        let html = insert_shelves(Html(base.clone()), &[], &[], &HashSet::new(), None);
        assert_eq!(html.0, base);
    }

    #[test]
    fn independent_shelf_insertion_does_not_invent_a_second_shelf() {
        let card = pages::PublicBookCard {
            id: 7,
            title: "Test".into(),
            language: "ru".into(),
            author_name: None,
            genres: Vec::new(),
        };
        let html = insert_shelves(
            Html(format!("<main>{DAY}{DISCOVERY}</main>")),
            &[],
            &[card],
            &HashSet::new(),
            None,
        );
        assert!(html.0.contains(DAY));
        assert!(html.0.contains("home-discovery-section"));
        assert!(!html.0.contains("home-day-section"));
    }
}
