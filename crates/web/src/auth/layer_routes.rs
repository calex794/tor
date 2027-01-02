//! S032: owner-only Layer management, no payment endpoint.
use super::{deny, AuthState};
use crate::{auth_cookies::private_response, author_pages};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
    Router,
};
use std::collections::HashSet;
use tor_books::{
    repositories::cover_slots::PgCoverSlots,
    services::owned_book_list::OwnedBooksPage,
};
use tor_commerce::{repositories::layers::PgLayers, services::layers::LayerService};
use tor_contracts::paid_delivery::PositiveId;

mod layer_books;
mod layer_cover_choice;
mod layer_create;
mod layer_offer_manage;
mod layer_paid_sales;
pub(super) mod owner_snapshots;
mod owner_list;

pub(super) fn routes() -> Router<AuthState> {
    Router::new()
        .merge(layer_books::routes())
        .merge(layer_cover_choice::routes())
        .merge(layer_create::routes())
        .merge(layer_offer_manage::routes())
        .merge(layer_paid_sales::routes())
}

pub(super) use owner_list::author_books;

pub(super) async fn author_index(
    state: &AuthState,
    actor: i64,
    page: &OwnedBooksPage,
    headers: &HeaderMap,
    navigation: Option<&author_pages::OwnedBookNavigation<'_>>,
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
    let layers = if layer_books::enabled() {
        let Ok(actor) = PositiveId::new(actor) else {
            return deny(StatusCode::SERVICE_UNAVAILABLE);
        };
        let service = LayerService::new(PgLayers::new(state.accounts.pool().clone()));
        match service.owned_layers(actor, 100).await {
            Ok(layers) if books.is_empty() && layers.is_empty() => None,
            Ok(layers) => Some(layers),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        None
    };
    let html = if let Some(navigation) = navigation {
        author_pages::index_snapshot(
            page,
            &covers,
            layers.as_deref(),
            &csrf,
            state.cover_upload_enabled,
            navigation,
        )
    } else if let Some(layers) = layers.as_deref() {
        author_pages::index_with_layers(page, &covers, layers, &csrf, state.cover_upload_enabled)
    } else {
        author_pages::index(page, &covers, &csrf, state.cover_upload_enabled)
    };
    private_response(html, &cookies)
}
