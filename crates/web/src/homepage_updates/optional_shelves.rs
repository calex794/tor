//! Two opt-in shelves share one deadline, one cover lookup and existing SSR authority.
use crate::{cover_http, pages, AppState};
use axum::response::Html;
use std::{collections::HashSet, time::Duration};
use tokio::time::Instant;
use tor_books::repositories::PgCatalog;
use tor_contracts::exposure::ObservationIssuer;
use tor_recommendations::repositories::{
    exposure::{HomeDiscoveryCache, PgExposure},
    PgRecommendations,
};
use tor_search::repositories::showcases::{CoReadCache, DayPopularityCache};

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
    // Keep the existing operational switch; do not introduce another flag.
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
    }
}

async fn day_cards(
    state: &AppState,
    digest: Option<[u8; 32]>,
) -> Option<Vec<pages::PublicBookCard>> {
    let cache = state.optional_home_shelves.day.as_ref()?;
    let books = cache.cards(digest, 12).await.ok()?;
    Some(books.into_iter().map(super::card).collect())
}

/// Share the day cache with the homepage. No request waits for aggregation.
pub(crate) async fn book_rank_cards(
    state: &AppState,
    digest: Option<[u8; 32]>,
) -> (Option<pages::PublicBookCard>, Option<pages::PublicBookCard>) {
    async fn first(
        cache: Option<&DayPopularityCache>,
        digest: Option<[u8; 32]>,
    ) -> Option<pages::PublicBookCard> {
        let books = cache?.cards(digest, 1).await.ok()?;
        books.into_iter().next().map(super::card)
    }
    tokio::join!(
        first(state.optional_home_shelves.day.as_ref(), digest),
        first(state.optional_home_shelves.week.as_ref(), digest)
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
    selection_elapsed: Duration,
}

pub(super) async fn select(state: &AppState, digest: Option<[u8; 32]>) -> Selection {
    let day_enabled = state.optional_home_shelves.day.is_some();
    let discovery_enabled = state.optional_home_shelves.discovery.is_some() && digest.is_some();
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
    let (day, discovery) = tokio::join!(day, discovery);
    Selection {
        day,
        discovery,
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
        selection_elapsed,
    } = selection;
    if day.is_empty() && discovery.is_empty() {
        return html;
    }
    // The shared allocator has already made these candidate IDs unique.
    let candidates = day.iter().chain(&discovery).cloned().collect::<Vec<_>>();
    // Account only for optional work; unrelated editorial/base I/O runs
    // under its own deadline and must not consume the optional cover budget.
    let remaining_budget = TOTAL_BUDGET.saturating_sub(selection_elapsed);
    let started = Instant::now();
    let cover_budget = remaining_budget.min(Duration::from_millis(30));
    let covers = tokio::time::timeout(
        cover_budget,
        cover_http::cover_card_ids(state.covers.as_ref(), &candidates),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let html = insert_shelves(html, &day, &discovery, &covers, issuer);
    let remaining = remaining_budget.saturating_sub(started.elapsed());
    if covers.is_empty() || remaining.is_zero() {
        return html;
    }
    let ids = candidates
        .iter()
        .filter(|book| covers.contains(&book.id))
        .map(|book| book.id)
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
