//! H/I wiring for F recommendations. No SQL and no client-provided actor identity.
use crate::auth_cookies::CookiePolicy;
use axum::{
    extract::DefaultBodyLimit,
    http::{header, HeaderValue},
    middleware,
    response::Response,
    routing::{get, post},
    Router,
};
use tor_accounts::repositories::PgAccounts;
use tor_books::repositories::recommendation_policy::PgRecommendationPolicy;
use tor_recommendations::repositories::PgRecommendations;

mod admin;
mod api;
mod author;
mod decorate;
mod home_cards;
mod organic;
mod pages;
pub(crate) use pages::settings_page;
pub(crate) mod shelf_card;
mod topics;
pub(crate) use api::retired;
pub(crate) mod visits;

#[derive(Clone)]
pub(crate) struct Runtime {
    pub(super) accounts: PgAccounts,
    pub(super) cookies: CookiePolicy,
    pub(super) store: PgRecommendations,
    pub(super) publishing: PgRecommendationPolicy,
    pub(super) enabled: bool,
    pub(super) covers: Option<crate::cover_delivery::CoverDelivery>,
}
impl Runtime {
    pub(crate) fn new(accounts: PgAccounts, cookies: CookiePolicy) -> Self {
        Self {
            store: PgRecommendations::new(accounts.pool().clone()),
            publishing: PgRecommendationPolicy::new(accounts.pool().clone()),
            accounts,
            cookies,
            enabled: crate::product_defaults::enabled("TOR_RECOMMENDATIONS_ENABLED"),
            covers: None,
        }
    }

    #[must_use]
    pub(crate) fn with_covers(
        mut self,
        covers: Option<crate::cover_delivery::CoverDelivery>,
    ) -> Self {
        self.covers = covers;
        self
    }
}

#[derive(Clone)]
pub(crate) struct ReaderContext(pub i64);

/// Canonical IDs reserved by the homepage before its SSR render.
#[derive(Clone)]
pub(crate) struct HomeOccupied(pub Vec<i64>);

/// Live book IDs already rendered in the selected private library panel.
#[derive(Clone)]
pub(crate) struct LibraryOccupied(pub Vec<i64>);

pub(crate) fn routes(state: Runtime) -> Router {
    Router::new()
        .route("/api/v1/recommendations", get(api::feed))
        .route("/api/v1/books/{id}/recommendations", get(api::book_feed))
        .route(
            "/api/v1/recommendations/impressions",
            post(api::impressions),
        )
        .route("/api/v1/recommendations/activate", post(api::activate))
        .route("/api/v1/discovery/activate", post(organic::activate))
        .route(
            "/api/v1/me/recommendation-feedback",
            get(api::feedback_list).post(api::feedback),
        )
        .route(
            "/odmen/recommendations",
            get(admin::shares_page).post(admin::shares_submit),
        )
        .route("/me/recommendations", get(pages::page))
        .route("/me/recommendations/topics", post(topics::submit))
        .route(
            "/odmen/recommendations/shelf-preview",
            get(admin::shelf::page),
        )
        .route("/me/recommendations/consent", post(pages::consent))
        .route("/me/recommendations/flow-consent", post(pages::consent))
        .route("/me/recommendations/feedback", post(pages::feedback))
        .route(
            "/api/v1/odmen/recommendations/contextual",
            get(admin::contextual::status).post(admin::contextual::control),
        )
        .route(
            "/odmen/recommendations/contextual",
            get(admin::contextual::page).post(admin::contextual::form),
        )
        .route("/api/v1/odmen/recommendations/quality", get(admin::quality))
        .route(
            "/api/v1/odmen/recommendations/control",
            post(admin::control),
        )
        .route(
            "/odmen/recommendations/manage",
            get(admin::page).post(admin::form_control),
        )
        .route(
            "/me/books/{id}/recommendations",
            get(author::page).post(author::save),
        )
        .route("/assets/recommendations.js", get(pages::script))
        .route("/assets/organic_discovery.js", get(organic::script))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .layer(middleware::map_response(private_robots))
        .with_state(state)
}

// Cover extractor rejections and redirects as well as successful private responses.
// Explicit static-asset caching and public book/reader HTML keep their own policies.
async fn private_robots(mut response: Response) -> Response {
    response
        .headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

pub(crate) fn instrument(app: Router, state: Option<Runtime>) -> Router {
    match state {
        Some(state) if state.enabled => {
            app.layer(middleware::from_fn_with_state(state, decorate::append))
        }
        _ => app,
    }
}
