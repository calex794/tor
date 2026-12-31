//! Owner-only NEwBOO-style new chapter form.
//! The suggested number is a read-only hint, not an allocation or permission.
use super::{deny, AuthorChapterState};
use crate::auth_cookies::private_response;
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use tor_accounts::services::security::generate_session_token;
use tor_books::{
    repositories::paid_storage::PgPaidStorage,
    services::{authoring::AuthorError, chapter_price_defaults::BookChapterPrice},
};

pub(super) async fn render_authenticated(
    state: AuthorChapterState,
    actor: i64,
    id: i64,
    headers: HeaderMap,
) -> Response {
    let is_public = match state.authoring.owned_book_is_public(actor, id).await {
        Ok(value) => value,
        Err(AuthorError::Missing) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let paid_enabled = match state.paid_author.as_ref() {
        Some(_) if is_public => true,
        Some(publisher) if publisher.supports_registration_drafts() => {
            match PgPaidStorage::new(state.accounts.pool().clone())
                .can_prepare_registration_paid(actor, id)
                .await
            {
                Ok(value) => value,
                Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
            }
        }
        _ => false,
    };
    let next_number = match state.authoring.next_owned_chapter_number(actor, id).await {
        Ok(number) => number,
        Err(AuthorError::Missing) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let default_price = if paid_enabled {
        match state.authoring.owned_chapter_price_default(actor, id).await {
            Ok(price) => price.map_or(0, BookChapterPrice::effective_minor),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        0
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let key = generate_session_token();
    private_response(
        crate::author_chapter_pages::new_chapter_with_price(
            id,
            &csrf,
            &key,
            paid_enabled,
            is_public,
            next_number,
            default_price,
        ),
        &cookies,
    )
}
