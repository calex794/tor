//! F-04 homepage orchestration: new additions and real free chapter releases.
//! This is a read-only public projection. B remains the only publisher.
use super::{cover_http, pages, public_cards, AppState};
use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
};
use std::collections::HashSet;
use tor_search::{
    domain::SearchBook,
    repositories::showcases::PgShowcases,
    services::showcases::{RecentShowcases, ReleaseShowcases, RisingShowcases},
    SearchError,
};


#[derive(Default)]
struct HomeTiming {
    latest: std::time::Duration,
    releases: std::time::Duration,
    rising: std::time::Duration,
    covers: std::time::Duration,
    render: std::time::Duration,
}

fn isolated_timing_enabled() -> bool {
    std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && std::env::var("GITHUB_REPOSITORY").as_deref() == Ok("calex794/tor")
        && std::env::var("GITHUB_HEAD_REF").as_deref() == Ok("i/tor-home-pool-profile-01")
        && std::env::var("DATABASE_URL").as_deref()
            == Ok("postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci")
        && std::env::var("TOR_CI_HOME_PHASE_TIMING").as_deref() == Ok("1")
}

fn ms(value: std::time::Duration) -> f64 {
    value.as_secs_f64() * 1000.0
}

pub(super) async fn page(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    observation: crate::editorial_http::display::Issuer,
) -> Result<Response, StatusCode> {
    let started = std::time::Instant::now();
    let mut timing = HomeTiming::default();
    let html = homepage(
        state.clone(),
        observation.as_ref().map(|value| value.0.clone()),
        &mut timing,
    )
    .await?;
    let public_elapsed = started.elapsed();
    let promo_started = std::time::Instant::now();
    let html = if let Some(editorial) = &state.editorial {
        let editorial = editorial.clone().with_home_covers(state.covers.clone());
        // Both alternative positions share one 400 ms budget, rather than
        // independently waiting 400 ms for each failed PostgreSQL selection.
        let without_promotion = Html(
            html.0
                .replace(crate::editorial_http::display::HOME_STRIP_MARKER, "")
                .replace(crate::editorial_http::display::MARKER, ""),
        );
        let select = async {
            let html = editorial
                .attach(
                    &headers,
                    tor_contracts::exposure::PromotionSlot::HomePromoStrip,
                    None,
                    html,
                    crate::editorial_http::display::issuer(&observation),
                )
                .await;
            // At most one prominent editorial home promotion.
            if html.0.contains("data-promo-strip") {
                Html(html.0.replace(crate::editorial_http::display::MARKER, ""))
            } else {
                editorial
                    .attach(
                        &headers,
                        tor_contracts::exposure::PromotionSlot::HomeFeatured,
                        None,
                        html,
                        crate::editorial_http::display::issuer(&observation),
                    )
                    .await
            }
        };
        tokio::time::timeout(std::time::Duration::from_millis(400), select)
            .await
            .unwrap_or(without_promotion)
    } else {
        html
    };
    let promo_elapsed = promo_started.elapsed();
    // Age and explicit Hide are response-specific, even if observation is unavailable.
    let mut response = html.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if isolated_timing_enabled() {
        let header = format!(
            "latest={:.3},releases={:.3},rising={:.3},covers={:.3},render={:.3},public={:.3},promo={:.3},total={:.3}",
            ms(timing.latest), ms(timing.releases), ms(timing.rising),
            ms(timing.covers), ms(timing.render), ms(public_elapsed),
            ms(promo_elapsed), ms(started.elapsed())
        );
        if let Ok(value) = HeaderValue::from_str(&header) {
            response.headers_mut().insert("x-tor-ci-home-phase-ms", value);
        }
    }
    Ok(response)
}

fn status(error: SearchError) -> StatusCode {
    match error {
        SearchError::Invalid => StatusCode::BAD_REQUEST,
        SearchError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

fn card(book: SearchBook) -> pages::PublicBookCard {
    pages::PublicBookCard {
        id: book.id,
        title: book.title,
        language: book.language,
        author_name: (!book.author_name.is_empty()).then_some(book.author_name),
        genres: book.genres,
    }
}

async fn homepage(
    state: AppState,
    issuer: Option<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>,
    timing: &mut HomeTiming,
) -> Result<Html<String>, StatusCode> {
    let Some(catalog) = state.postgres.as_ref() else {
        return Ok(pages::home(&public_cards(state.books.as_ref(), 6).await?));
    };
    let repository = PgShowcases::new(catalog.pool());
    let phase = std::time::Instant::now();
    let latest = RecentShowcases::new(&repository)
        .latest_added(None, 12)
        .await
        .map_err(status)?
        .into_iter()
        .map(card)
        .collect::<Vec<_>>();
    timing.latest = phase.elapsed();
    let phase = std::time::Instant::now();
    let releases = ReleaseShowcases::new(&repository)
        .recent_free_releases(12)
        .await
        .map_err(status)?
        .into_iter()
        .map(card)
        .collect::<Vec<_>>();

    timing.releases = phase.elapsed();
    let phase = std::time::Instant::now();
    // Opt in only after a real-data PostgreSQL timing and abuse review.
    let rising = if std::env::var("TOR_RISING_SHELF_ENABLED").as_deref() == Ok("1") {
        RisingShowcases::new(&repository)
            .rising_free_readers(12)
            .await
            .map_err(status)?
            .into_iter()
            .map(card)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };

    timing.rising = phase.elapsed();
    let phase = std::time::Instant::now();
    let mut cover_candidates = latest.clone();
    let mut ids = cover_candidates
        .iter()
        .map(|book| book.id)
        .collect::<HashSet<_>>();
    for book in &releases {
        if ids.insert(book.id) {
            cover_candidates.push(book.clone());
        }
    }
    for book in &rising {
        if ids.insert(book.id) {
            cover_candidates.push(book.clone());
        }
    }
    let covers = cover_http::cover_card_ids(state.covers.as_ref(), &cover_candidates).await?;
    timing.covers = phase.elapsed();
    let phase = std::time::Instant::now();
    let html = cover_http::homepage_with_cdn(
        &state,
        &latest,
        &releases,
        &rising,
        &covers,
        issuer.as_deref(),
    )
    .await?;
    timing.render = phase.elapsed();
    Ok(html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_preserves_canonical_public_book_id() {
        let mapped = card(SearchBook {
            id: 77,
            title: "Глава вышла".into(),
            language: "ru".into(),
            author_name: String::new(),
            genres: vec!["Система".into()],
            tags: Vec::new(),
            fandoms: Vec::new(),
        });
        assert_eq!(mapped.id, 77);
        assert_eq!(mapped.author_name, None);
        assert_eq!(mapped.genres, vec!["Система"]);
    }
}
