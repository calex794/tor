//! S032: owner-only Layer management, no payment endpoint.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, author_pages};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
    Router,
};
use std::collections::HashSet;
use tor_books::{repositories::cover_slots::PgCoverSlots, services::authoring::OwnedBookCard};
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

pub(super) async fn author_index(
    state: &AuthState,
    actor: i64,
    books: &[OwnedBookCard],
    headers: &HeaderMap,
) -> Response {
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let covers = if state.cover_upload_enabled && !books.is_empty() {
        let ids: Vec<_> = books
            .iter()
            .filter_map(|book| u64::try_from(book.id).ok())
            .collect();
        PgCoverSlots::new(state.accounts.pool().clone())
            .public_card_ids(&ids)
            .await
            .unwrap_or_default()
    } else {
        HashSet::new()
    };
    if !layer_books::enabled() {
        return private_response(author_pages::index(books, &covers, &csrf), &cookies);
    }
    let actor = match PositiveId::new(actor) {
        Ok(id) => id,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let service = LayerService::new(PgLayers::new(state.accounts.pool().clone()));
    let owned = service.owned_layers(actor, 100).await;
    match owned {
        Ok(layers) if books.is_empty() && layers.is_empty() => {
            private_response(author_pages::index(books, &covers, &csrf), &cookies)
        }
        Ok(layers) => private_response(
            author_pages::index_with_layers(books, &covers, &layers, &csrf),
            &cookies,
        ),
        Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
