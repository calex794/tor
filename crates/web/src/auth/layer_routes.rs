//! S032: owner-only Layer management, no payment endpoint.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, author_pages};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Router,
};
use serde::Deserialize;
use std::collections::HashSet;
use tor_books::{
    repositories::cover_slots::PgCoverSlots,
    services::{authoring::AuthorError, owned_book_list::OwnedBooksPage},
};
use tor_commerce::{repositories::layers::PgLayers, services::layers::LayerService};
use tor_contracts::paid_delivery::PositiveId;

mod layer_books;
mod layer_cover_choice;
mod layer_create;
mod layer_offer_manage;
mod layer_paid_sales;

pub(super) fn routes() -> Router<AuthState> {
    Router::new()
        .merge(layer_books::routes())
        .merge(layer_cover_choice::routes())
        .merge(layer_create::routes())
        .merge(layer_offer_manage::routes())
        .merge(layer_paid_sales::routes())
}

#[derive(Deserialize, Default)]
pub(super) struct OwnerBooksQuery {
    q: Option<String>,
    status: Option<String>,
    before: Option<i64>,
}

pub(super) async fn author_books(
    State(state): State<AuthState>,
    Query(query): Query<OwnerBooksQuery>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(axum::response::Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    match state
        .authoring
        .list_owned_books_page(
            actor,
            query.q.as_deref(),
            query.status.as_deref(),
            query.before,
        )
        .await
    {
        Ok(page) => author_index(&state, actor, &page, &headers).await,
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn author_index(
    state: &AuthState,
    actor: i64,
    page: &OwnedBooksPage,
    headers: &HeaderMap,
) -> Response {
    let books = &page.books;
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let covers = if state.cover_upload_enabled && !books.is_empty() {
        let ids: Vec<_> = books
            .iter()
            .filter_map(|book| u64::try_from(book.id).ok())
            .collect();
        PgCoverSlots::new(state.accounts.pool().clone())
            .owner_cover_ids(actor, &ids)
            .await
            .unwrap_or_default()
    } else {
        HashSet::new()
    };
    if !layer_books::enabled() {
        return private_response(
            author_pages::index(page, &covers, &csrf, state.cover_upload_enabled),
            &cookies,
        );
    }
    let Ok(actor) = PositiveId::new(actor) else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let service = LayerService::new(PgLayers::new(state.accounts.pool().clone()));
    let owned = service.owned_layers(actor, 100).await;
    match owned {
        Ok(layers) if books.is_empty() && layers.is_empty() => private_response(
            author_pages::index(page, &covers, &csrf, state.cover_upload_enabled),
            &cookies,
        ),
        Ok(layers) => private_response(
            author_pages::index_with_layers(
                page,
                &covers,
                &layers,
                &csrf,
                state.cover_upload_enabled,
            ),
            &cookies,
        ),
        Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
