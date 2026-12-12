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
    services::showcases::{HomeShowcases, RecentShowcases, ReleaseShowcases, RisingShowcases},
    SearchError,
};

pub(super) async fn page(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    observation: crate::editorial_http::display::Issuer,
) -> Result<Response, StatusCode> {
    let html = homepage(
        state.clone(),
        observation.as_ref().map(|value| value.0.clone()),
    )
    .await?;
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
    // Age and explicit Hide are response-specific, even if observation is unavailable.
    let mut response = html.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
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

// Evidence-only A/B switch; one binary and runner, no production opt-in.
fn isolated_batch_variant() -> bool {
    static BATCH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *BATCH.get_or_init(|| {
        std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("GITHUB_REPOSITORY").as_deref() == Ok("calex794/tor")
            && std::env::var("GITHUB_HEAD_REF").as_deref() == Ok("i/tor-home-load-01")
            && std::env::var("DATABASE_URL").as_deref()
                == Ok("postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci")
            && std::env::var("TOR_CI_HOME_BATCH_VARIANT").as_deref() == Ok("batch")
    })
}

pub(super) async fn homepage(
    state: AppState,
    issuer: Option<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>,
) -> Result<Html<String>, StatusCode> {
    let Some(catalog) = state.postgres.as_ref() else {
        return Ok(pages::home(&public_cards(state.books.as_ref(), 6).await?));
    };
    let repository = PgShowcases::new(catalog.pool());
    let (latest, releases) = if isolated_batch_variant() {
        let shelves = HomeShowcases::new(&repository)
            .public_shelves(12)
            .await
            .map_err(status)?;
        let latest = shelves.latest.into_iter().map(card).collect::<Vec<_>>();
        let releases = shelves.releases.into_iter().map(card).collect::<Vec<_>>();
        (latest, releases)
    } else {
        let latest = RecentShowcases::new(&repository)
            .latest_added(None, 12)
            .await
            .map_err(status)?
            .into_iter()
            .map(card)
            .collect::<Vec<_>>();
        let releases = ReleaseShowcases::new(&repository)
            .recent_free_releases(12)
            .await
            .map_err(status)?
            .into_iter()
            .map(card)
            .collect::<Vec<_>>();
        (latest, releases)
    };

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
    let html = cover_http::homepage_with_cdn(
        &state,
        &latest,
        &releases,
        &rising,
        &covers,
        issuer.as_deref(),
    )
    .await?;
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
