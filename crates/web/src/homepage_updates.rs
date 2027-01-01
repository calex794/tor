//! F-04 homepage orchestration: new additions and real free chapter releases.
//! This is a read-only public projection. B remains the only publisher.
mod active_reading;
mod continuation;
mod groups;
pub(crate) mod metadata;
pub(super) mod optional_shelves;
mod rank_panel;
mod release_feed;
mod releases_markup;
mod shelf_allocation;
pub(crate) mod visibility;
use super::{cover_http, pages, public_cards, AppState};
use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
};
use tor_search::{
    domain::SearchBook, repositories::showcases::PgShowcases, services::showcases::RecentShowcases,
    SearchError,
};

pub(super) async fn page(
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::OriginalUri(uri): axum::extract::OriginalUri,
    headers: axum::http::HeaderMap,
    observation: crate::editorial_http::display::Issuer,
) -> Result<Response, StatusCode> {
    let session_digest = state
        .follow_control
        .as_ref()
        .and_then(|control| control.browser_context().1.session_token(&headers))
        .map(|token| tor_accounts::services::security::session_token_digest(&token));
    if let Some(request) = release_feed::request(uri.query())? {
        return release_feed::page(&state, session_digest, request).await;
    }
    let issuer = observation.as_ref().map(|value| value.0.clone());
    let period = rank_panel::Period::from_query(uri.query());
    let (html, occupied) =
        homepage_with_session(state, issuer, session_digest, &headers, period).await?;
    // Age and explicit Hide are response-specific, even if observation is unavailable.
    let mut response = html.into_response();
    response
        .extensions_mut()
        .insert(crate::recommendation_http::HomeOccupied(occupied));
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

async fn homepage_with_session(
    state: AppState,
    issuer: Option<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>,
    session_digest: Option<[u8; 32]>,
    headers: &axum::http::HeaderMap,
    period: rank_panel::Period,
) -> Result<(Html<String>, Vec<i64>), StatusCode> {
    let visible = visibility::Visibility::from_headers(headers);
    let Some(catalog) = state.postgres.as_ref() else {
        let books = public_cards(state.books.as_ref(), 6).await?;
        let occupied = books
            .iter()
            .filter_map(|book| i64::try_from(book.id).ok())
            .collect();
        return Ok((Html(visible.apply(pages::home(&books).0)), occupied));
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
    let latest = if visible.shows("latest") || visible.shows("genres") {
        RecentShowcases::new(&repository)
            .latest_added(None, 24)
            .await
            .map_err(status)?
            .into_iter()
            .map(card)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    // Check the authorized candidate list before deduplication, not the
    // resulting allocation. Hidden shelves must not masquerade as an empty catalogue.
    let no_latest_candidates =
        (visible.shows("latest") || visible.shows("genres")) && latest.is_empty();
    let mut release_details = std::collections::HashMap::new();
    let releases = if visible.shows("releases") {
        repository
            .recent_free_release_rows(24)
            .await
            .map_err(status)?
            .into_iter()
            .map(|row| {
                if let Some(chapter) = row.chapter {
                    release_details.insert(row.book.id, chapter);
                }
                card(row.book)
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };

    let editorial = state
        .editorial
        .clone()
        .map(|runtime| runtime.with_home_covers(state.covers.clone()));
    let priority = async {
        match &editorial {
            Some(runtime) => Some(runtime.home_priority(headers).await),
            None => None,
        }
    };
    let (mut optional, priority, resume) = tokio::join!(
        optional_shelves::select(&state, session_digest, period, visible),
        priority,
        tokio::time::timeout(
            std::time::Duration::from_millis(150),
            continuation::select(&state, session_digest, visible),
        )
    );
    let resume = resume.unwrap_or_default();
    let mut reserved = priority
        .as_ref()
        .map(|plan| plan.reserved())
        .unwrap_or_default();
    // Personal resume cards are navigation, not discovery impressions.
    // Avoid reusing their books in the remaining organic selections.
    reserved.extend(resume.iter().map(|row| row.book_id));
    reserved.sort_unstable();
    reserved.dedup();
    // A book has one discovery card/observation per home response. Reserved editorial
    // positions win; the selected rank panel then reserves its own five IDs.
    optional
        .rank
        .retain(|(book, _)| i64::try_from(book.id).is_ok_and(|id| !reserved.contains(&id)));
    optional.rank.truncate(5);
    reserved.extend(
        optional
            .rank
            .iter()
            .filter_map(|(book, _)| i64::try_from(book.id).ok()),
    );
    let mut seen = reserved
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    optional
        .active
        .retain(|(book, _)| i64::try_from(book.id).is_ok_and(|id| seen.insert(id)));
    optional.active.truncate(8);
    reserved.extend(
        optional
            .active
            .iter()
            .filter_map(|(book, _)| i64::try_from(book.id).ok()),
    );
    let base = shelf_allocation::allocate_visible(
        latest,
        releases,
        std::mem::take(&mut optional.rising),
        &mut optional.day,
        &mut optional.discovery,
        &reserved,
        visible,
    );
    let mut taken = reserved
        .iter()
        .copied()
        .collect::<std::collections::HashSet<_>>();
    taken.extend(
        base.latest
            .iter()
            .chain(&base.releases)
            .chain(&base.rising)
            .chain(&base.genres)
            .chain(&optional.day)
            .chain(&optional.discovery)
            .filter_map(|book| i64::try_from(book.id).ok()),
    );
    optional
        .completed
        .retain(|book| i64::try_from(book.id).is_ok_and(|id| taken.insert(id)));
    optional.completed.truncate(12);
    let cover_candidates = base
        .latest
        .iter()
        .chain(&base.releases)
        .chain(&base.rising)
        .chain(&base.genres)
        .cloned()
        .collect::<Vec<_>>();
    let mut excluded = reserved;
    excluded.extend(
        cover_candidates
            .iter()
            .chain(&optional.day)
            .chain(&optional.discovery)
            .chain(&optional.completed)
            .filter_map(|book| i64::try_from(book.id).ok()),
    );
    excluded.sort_unstable();
    excluded.dedup();
    let promotion = async {
        match (editorial.as_ref(), priority) {
            (Some(runtime), Some(plan)) => Some(
                runtime
                    .complete_home(headers, plan, &excluded, issuer.as_deref())
                    .await,
            ),
            _ => None,
        }
    };
    let organic = async {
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
        Ok::<_, StatusCode>(
            optional_shelves::attach(&state, optional, html, issuer.as_deref()).await,
        )
    };
    let (promotion, html) = tokio::join!(promotion, organic);
    let html = html?;
    let html = match promotion {
        Some(markup) => {
            excluded.extend_from_slice(markup.occupied());
            markup.insert(html)
        }
        None => html,
    };
    excluded.sort_unstable();
    excluded.dedup();
    let release_ids = base
        .releases
        .iter()
        .filter_map(|book| i64::try_from(book.id).ok())
        .collect::<Vec<_>>();
    let metadata = tokio::time::timeout(
        std::time::Duration::from_millis(50),
        repository.home_card_metadata(&excluded),
    );
    let states = tokio::time::timeout(std::time::Duration::from_millis(50), async {
        let Some(digest) = session_digest else {
            return Vec::new();
        };
        tor_reading::repositories::library::PgLibrary::new(catalog.pool())
            .home_update_states(&digest, &release_ids)
            .await
            .unwrap_or_default()
    });
    let resume_markup = tokio::time::timeout(
        std::time::Duration::from_millis(50),
        continuation::markup(&state, &resume),
    );
    let (metadata, states, resume_markup) = tokio::join!(metadata, states, resume_markup);
    let metadata = metadata.ok().and_then(Result::ok).unwrap_or_default();
    let html = self::metadata::attach(html, &metadata);
    let html = releases_markup::attach(
        html,
        &base.releases,
        &release_details,
        &states.unwrap_or_default(),
    );
    let html = Html(
        html.0
            .replacen("<!--HOME_RELEASE_FEED_LINK-->", release_feed::HOME_LINK, 1),
    );
    let html = html.0.replacen(
        "<!--HOME_CONTINUE-->",
        &resume_markup.unwrap_or_default(),
        1,
    );
    let html = if no_latest_candidates && excluded.is_empty() {
        pages::empty_home_shelves(html)
    } else {
        html
    };
    Ok((Html(visible.apply(html)), excluded))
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
