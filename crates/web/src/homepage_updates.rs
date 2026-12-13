//! F-04 homepage orchestration: new additions and real free chapter releases.
//! This is a read-only public projection. B remains the only publisher.
pub(super) mod optional_shelves;
mod shelf_allocation;
use super::{cover_http, pages, public_cards, AppState};
use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
};
use tor_search::{
    domain::SearchBook,
    repositories::showcases::PgShowcases,
    services::showcases::{RecentShowcases, ReleaseShowcases, RisingShowcases},
    SearchError,
};

pub(super) async fn page(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    observation: crate::editorial_http::display::Issuer,
) -> Result<Response, StatusCode> {
    let session_digest = state
        .follow_control
        .as_ref()
        .and_then(|control| control.browser_context().1.session_token(&headers))
        .map(|token| tor_accounts::services::security::session_token_digest(&token));
    let issuer = observation.as_ref().map(|value| value.0.clone());
    let html = if session_digest.is_some() {
        homepage_with_session(state.clone(), issuer, session_digest).await?
    } else {
        homepage(state.clone(), issuer).await?
    };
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
            if html.0.contains("data-home-editorial") {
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

pub(super) async fn homepage(
    state: AppState,
    issuer: Option<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>,
) -> Result<Html<String>, StatusCode> {
    homepage_with_session(state, issuer, None).await
}

async fn homepage_with_session(
    state: AppState,
    issuer: Option<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>,
    session_digest: Option<[u8; 32]>,
) -> Result<Html<String>, StatusCode> {
    let Some(catalog) = state.postgres.as_ref() else {
        return Ok(pages::home(&public_cards(state.books.as_ref(), 6).await?));
    };
    // The frozen historical debug acceptance schema predates topic settings.
    // Reuse REC's exact schema gate; never downgrade a live-schema failure.
    #[cfg(debug_assertions)]
    let session_digest = if session_digest.is_some()
        && !tor_recommendations::repositories::PgRecommendations::new(catalog.pool())
            .topic_preferences_available()
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    {
        None
    } else {
        session_digest
    };
    let repository = PgShowcases::new(catalog.pool()).with_session_digest(session_digest);
    let latest = RecentShowcases::new(&repository)
        .latest_added(None, 24)
        .await
        .map_err(status)?
        .into_iter()
        .map(card)
        .collect::<Vec<_>>();
    let releases = ReleaseShowcases::new(&repository)
        .recent_free_releases(24)
        .await
        .map_err(status)?
        .into_iter()
        .map(card)
        .collect::<Vec<_>>();

    // Opt in only after a real-data PostgreSQL timing and abuse review.
    let rising = if std::env::var("TOR_RISING_SHELF_ENABLED").as_deref() == Ok("1") {
        RisingShowcases::new(&repository)
            .rising_free_readers(24)
            .await
            .map_err(status)?
            .into_iter()
            .map(card)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };

    let mut optional = optional_shelves::select(&state, session_digest).await;
    let base = shelf_allocation::allocate(
        latest,
        releases,
        rising,
        &mut optional.day,
        &mut optional.discovery,
    );
    let cover_candidates = base
        .latest
        .iter()
        .chain(&base.releases)
        .chain(&base.rising)
        .chain(&base.genres)
        .cloned()
        .collect::<Vec<_>>();
    let covers = cover_http::cover_card_ids(state.covers.as_ref(), &cover_candidates).await?;
    let html = cover_http::homepage_with_cdn(
        &state,
        &base.latest,
        &base.releases,
        &base.rising,
        &base.genres,
        &covers,
        issuer.as_deref(),
    )
    .await?;
    Ok(optional_shelves::attach(&state, optional, html, issuer.as_deref()).await)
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
