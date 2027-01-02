//! Canonical public Book detail composition; all existing route guards stay in place.
use super::{
    auth_cookies, book_error, book_error_pages, book_rating_context, book_related_public,
    cover_http, editorial_http, package_purchase_link, pages, public_reader_http, reading_status,
    seo_http, AppState, TocQuery,
};
use axum::{
    extract::{OriginalUri, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
};
use tor_books::services::GetPublicBook;

mod pending;

pub(super) async fn book_detail(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<TocQuery>,
    headers: HeaderMap,
    observation: editorial_http::display::Issuer,
) -> Response {
    // Require the canonical numeric spelling before consulting public book data.
    if !tor_search::domain::seo_urls::BookUrl::from_id(id)
        .is_some_and(|book_url| book_url.matches_path(uri.path()))
    {
        return auth_cookies::private_response(StatusCode::NOT_FOUND, &[]);
    }
    if let Some(response) = super::book_detail_shell::theme_response(&state, &uri) {
        return response;
    }
    if let Some(reader) = state.reader.as_ref() {
        let limit = query.limit.unwrap_or(100);
        let digest = public_reader_http::reader_session_digest(&state, &headers);
        let (book, presentation) = match reader
            .public_book_page_with_presentation_for_session(
                id,
                limit,
                query.after.as_deref(),
                digest.as_ref(),
            )
            .await
        {
            Ok(Some(book)) => book,
            Ok(None) => {
                if let Some(response) =
                    super::book_follow_page::owner_preview::private_book_response(
                        &state, &headers, id, &uri, &query,
                    )
                    .await
                {
                    return response;
                }
                if let Some(response) =
                    pending::response(&state, &headers, id, &uri, &query, digest.as_ref()).await
                {
                    return response;
                }
                return book_error(&state, StatusCode::NOT_FOUND).await;
            }
            Err(error) => {
                let status = reading_status(error);
                if matches!(status, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN)
                    && let Some(response) =
                        super::book_follow_page::owner_preview::private_book_response(
                            &state, &headers, id, &uri, &query,
                        )
                        .await
                {
                    return response;
                }
                return book_error_pages::toc_error(&state, status, id, &query).await;
            }
        };
        let has_cover = if let Some(delivery) = state.covers.as_ref() {
            match delivery.available_card_ids(&[book.id]).await {
                Ok(ids) => ids.contains(&book.id),
                Err(_) => return book_error(&state, StatusCode::SERVICE_UNAVAILABLE).await,
            }
        } else {
            false
        };
        if let Some(catalog) = state.postgres.as_ref() {
            let id = match i64::try_from(book.id) {
                Ok(id) => id,
                Err(_) => return book_error(&state, StatusCode::NOT_FOUND).await,
            };
            let (stars, count) =
                match book_rating_context::for_book(catalog, id, digest.as_ref()).await {
                    Ok(Some(context)) => context,
                    Ok(None) => return book_error(&state, StatusCode::NOT_FOUND).await,
                    Err(status) => return book_error(&state, status).await,
                };
            let html = if state.paid_batch_browser_enabled {
                pages::book_detail_with_chapters_cover_stars_batch(
                    &book, limit, has_cover, &stars, true,
                )
            } else {
                pages::book_detail_with_chapters_cover_stars(&book, limit, has_cover, &stars)
            };
            let html = pages::book_detail_presentation::attach(
                html,
                &presentation,
                &book.genres,
                state.follow_control.as_ref(),
            )
            .await;
            let (html, read_state) =
                super::book_detail_toc::attach(&state, &headers, &book, &presentation, html).await;
            let html =
                match package_purchase_link::attach(&state, &headers, catalog, id, html).await {
                    Ok(html) => html,
                    Err(status) => return book_error(&state, status).await,
                };
            let (html, related_ids) =
                match book_related_public::attach(catalog, book.id, count, html).await {
                    Ok(result) => result,
                    Err(status) => return book_error(&state, status).await,
                };
            let html = super::book_detail_collections::attach(
                &state,
                id,
                &presentation,
                digest.as_ref(),
                html,
            )
            .await;
            let html = super::book_detail_shelves::attach(
                &state,
                &headers,
                id,
                presentation.creator_user_id.is_some(),
                html,
                &related_ids,
                editorial_http::display::issuer(&observation),
            )
            .await;
            let html = editorial_http::display::book(&state, &headers, id, html, observation).await;
            let upcoming = super::book_detail_toc::upcoming_page(
                &state,
                book.id,
                digest.as_ref(),
                query.upcoming_after.unwrap_or(0),
            )
            .await;
            let has_upcoming = upcoming.is_some();
            let html = super::book_detail_toc::attach_upcoming(
                html,
                book.id,
                query.upcoming_after.unwrap_or(0),
                upcoming.as_ref(),
            );
            let html = seo_http::decorate_book(&state, &book, uri.query().is_none(), html).await;
            let html = super::book_detail_shell::decorate(html, &uri);
            let mut response =
                cover_http::book_html(&state, &headers, book.id, html, &query, &read_state).await;
            if has_upcoming {
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("private, no-store"),
                );
            }
            return response;
        }
        let html = pages::book_detail_with_chapters_cover(&book, limit, has_cover);
        let html = pages::book_detail_presentation::attach(
            html,
            &presentation,
            &book.genres,
            state.follow_control.as_ref(),
        )
        .await;
        let (html, read_state) =
            super::book_detail_toc::attach(&state, &headers, &book, &presentation, html).await;
        let html = Html(html.0.replace("<!--BOOK_LIKES-->", ""));
        let html = seo_http::decorate_book(&state, &book, uri.query().is_none(), html).await;
        let html = super::book_detail_shell::decorate(html, &uri);
        return cover_http::book_html(&state, &headers, book.id, html, &query, &read_state).await;
    }
    let repo = state.books.as_ref();
    let book = match GetPublicBook::new(repo).execute(id).await {
        Ok(Some(book)) => book,
        Ok(None) => return book_error(&state, StatusCode::NOT_FOUND).await,
        Err(_) => return book_error(&state, StatusCode::SERVICE_UNAVAILABLE).await,
    };
    let html = pages::book_detail(&pages::PublicBookCard {
        id: book.id(),
        title: book.title().into(),
        language: book.key().target_language().into(),
        author_name: None,
        genres: Vec::new(),
    });
    let html = super::book_detail_shell::decorate(html, &uri);
    Html(
        html.0
            .replace("<!--BOOK_FOLLOW_ACTION-->", "")
            .replace("<!--BOOK_LIKES-->", ""),
    )
    .into_response()
}
