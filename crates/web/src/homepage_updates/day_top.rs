//! Optional daily shelf; neither aggregate refresh nor cover failures block home.
use crate::{cover_http, pages, AppState};
use axum::response::Html;
use std::time::Duration;
use tokio::time::Instant;
use tor_books::repositories::PgCatalog;
use tor_contracts::exposure::ObservationIssuer;
use tor_search::repositories::showcases::DayPopularityCache;

const PLACEHOLDER: &str = r#"<div data-tor-home-block="day"></div>"#;
const TOTAL_BUDGET: Duration = Duration::from_millis(200);

pub(crate) fn configured(catalog: Option<&PgCatalog>) -> Option<DayPopularityCache> {
    if std::env::var("TOR_DAY_POPULARITY_ENABLED").as_deref() != Ok("1") {
        return None;
    }
    Some(DayPopularityCache::new(catalog?.pool()))
}

pub(super) async fn attach(
    state: &AppState,
    digest: Option<[u8; 32]>,
    html: Html<String>,
    issuer: Option<&dyn ObservationIssuer>,
) -> Html<String> {
    let Some(cache) = state.day_popularity.as_ref() else {
        return html;
    };
    if !html.0.contains(PLACEHOLDER) {
        return html;
    }
    let started = Instant::now();
    let selected = tokio::time::timeout(Duration::from_millis(150), cache.cards(digest, 12)).await;
    let Ok(Ok(books)) = selected else {
        return html;
    };
    if books.is_empty() {
        return html;
    }
    let books = books.into_iter().map(super::card).collect::<Vec<_>>();
    let cover_budget = TOTAL_BUDGET
        .saturating_sub(started.elapsed())
        .min(Duration::from_millis(30));
    let covers = tokio::time::timeout(
        cover_budget,
        cover_http::cover_card_ids(state.covers.as_ref(), &books),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let markup = pages::day_popularity_section(&books, &covers, issuer);
    let remaining = TOTAL_BUDGET.saturating_sub(started.elapsed());
    let markup = if covers.is_empty() || remaining.is_zero() {
        markup
    } else {
        let ids = books
            .iter()
            .filter(|book| covers.contains(&book.id))
            .map(|book| book.id)
            .collect::<Vec<_>>();
        match tokio::time::timeout(
            remaining,
            cover_http::opt_in_cdn_html(state.covers.as_ref(), Html(markup.clone()), &ids),
        )
        .await
        {
            Ok(Ok((projected, _))) => projected.0,
            _ => markup,
        }
    };
    Html(html.0.replacen(
        PLACEHOLDER,
        &format!(r#"<div data-tor-home-block="day">{markup}</div>"#),
        1,
    ))
}
