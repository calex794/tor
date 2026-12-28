#![forbid(unsafe_code)]
use crate::{
    auth_cookies::{deny, private_response, CookiePolicy},
    author_chapter_http, author_chapter_pages, author_cover_http, author_pages, pages,
    password_jobs::PasswordJobs,
};
use axum::{
    extract::{DefaultBodyLimit, Form, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::sync::Arc;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::cover_slots::{PgCoverSlots, PublicCoverKind};
use tor_books::{repositories::postgres::PgAuthoring, services::authoring::AuthorError};
use tor_ingest::services::cover_jobs::CoverObjectStore;
use tor_reading::domain::renderer::valid_reader_length;
use tor_reading::repositories::PgReader;
use tor_reading::repositories::{
    PgContinuationDemand, PgFollowUpdates, PgLibrary, PgNotificationPreferences, PgReadingProgress,
    PgReadingSync,
};
use tor_reading::services::progress::{ProgressError, ReadingPlace};
mod access_audit;
mod account_form_http;
mod account_home;
mod admin_creator_payouts;
mod admin_entry;
mod admin_jobs;
mod admin_mail;
mod admin_mail_routes;
mod admin_refund_review;
#[cfg(feature = "s3-free")]
mod admin_s3;
mod admin_seo;
mod admin_traffic;
mod audience_http;
pub(crate) mod auth_observation;
mod author_book_page;
mod author_opening_settings;
mod author_price_defaults;
mod batch_checkout_browser;
pub(crate) mod behavior_consent;
mod book_access_level;
mod book_comments;
mod book_description;
mod book_follow_actions;
mod book_lifecycle;
mod book_likes;
pub(crate) mod book_metadata_import;
mod book_ordinary_deletion;
mod book_origin_metadata;
mod book_ownership_finance;
mod book_project_status;
mod book_reading_stats;
mod book_registration_http;
mod book_related;
mod book_rooms;
mod book_shares;
mod book_sources;
mod book_stars;
mod book_stats_http;
mod book_title_suggestions;
mod book_titles;
mod chapter_comments;
mod chapter_thanks;
mod checkout;
mod checkout_browser;
mod collections;
mod complete_chapter;
mod continuation_demand;
mod continuation_stats;
mod creator_finance;
mod creator_follows;
mod direct_swap_browser;
mod email_confirmation;
mod flow_reading;
mod follow_read_state;
mod followed_purchase_links;
mod friendship;
mod group_mail;
pub(crate) mod honeypot;
mod inbox;
mod layer_checkout_api;
mod layer_routes;
mod layer_storefront;
mod library_actions;
mod library_page;
pub(crate) mod login_limiter;
mod mail;
mod mail_api;
mod mail_book_previews;
mod mail_pages;
mod moderation_books;
mod moderation_confirm;
mod moderation_covers;
mod notification_proof_delivery;
mod notification_settings;
mod notifications;
mod package_covers;
mod paid_completion;
mod password_change;
mod password_reset;
mod personal_books;
mod postbox_feedback;
mod private_reader;
mod profile_http;
mod public_profile;
mod purchased_library;
mod rankings;
mod referral_alias;
mod referral_capture;
mod referral_dashboard;
mod referral_routes;
mod registration_mail;
mod reply_read_state;
mod reset_delivery;
pub(crate) mod reset_queue;
mod saved_free_chapters;
pub(crate) mod security_retention;
mod session_security;
mod settings_routes;
mod support_bundle;
mod surprise_admin;
pub(crate) mod surprise_http;
mod sync_actions;
mod teams;
mod text_issues;
mod types;
use types::*;
mod constructors;
pub(crate) use constructors::{
    router, router_with_cover_uploads, router_with_paid_reader, router_with_paid_reader_author,
};
#[cfg(feature = "s3-free")]
mod free_author;
#[cfg(feature = "s3-free")]
pub(crate) use free_author::{
    router_with_free_author, router_with_paid_and_free_author, router_with_paid_reader_free_author,
};

fn router_inner(
    accounts: PgAccounts,
    reader: PgReader,
    secure: bool,
    origin: String,
    storage: Option<Arc<dyn CoverObjectStore>>,
    paid_reader_available: bool,
    authors: AuthorPublishers,
) -> Router {
    let (paid_author, free_author) = authors;
    let reset_queue = reset_queue::ResetQueue::from_env();
    // Selecting the queue, even with invalid configuration, must never
    // silently fall back to the historical local MTA.
    let reset_delivery = if reset_queue::queue_selected() {
        None
    } else {
        reset_delivery::ResetDelivery::from_env(&origin)
    };
    let notification_proof_delivery = notification_proof_delivery::ProofDelivery::from_env(&origin);
    let cookies = CookiePolicy { secure, origin };
    let pool = accounts.pool().clone();
    let postbox_routes = postbox_feedback::router_from_env(&accounts, secure);
    let rec_runtime = crate::recommendation_http::Runtime::new(accounts.clone(), cookies.clone());
    let audience_routes = audience_http::routes(accounts.clone(), cookies.clone());
    let editorial_routes = crate::editorial_http::routes(accounts.clone(), cookies.clone());
    let paid_author_available = paid_author.is_some();
    let chapter_routes = author_chapter_http::router(
        accounts.clone(),
        cookies.clone(),
        paid_author,
        free_author.clone(),
    );
    let layer_pages_enabled = crate::product_defaults::enabled("TOR_LAYER_PAGES_ENABLED");
    let social_routes = personal_books::router(accounts.clone(), cookies.clone())
        .merge(teams::router(accounts.clone(), cookies.clone()))
        .merge(collections::router(accounts.clone(), cookies.clone()))
        .merge(book_shares::router(
            accounts.clone(),
            cookies.clone(),
            (paid_reader_available, layer_pages_enabled),
        ));
    let cover_routes = storage
        .as_ref()
        .map(|store| author_cover_http::router(accounts.clone(), cookies.clone(), store.clone()));
    let flow_reading::Stores {
        progress,
        sync,
        bookmarks,
        book_follows,
    } = flow_reading::stores(&accounts);
    let demand = PgContinuationDemand::new(accounts.pool().clone());
    let creator_follows = tor_social::services::follow::PgCreatorFollows::new(pool.clone());
    let follow_updates = PgFollowUpdates::new(accounts.pool().clone());
    let rankings = tor_recommendations::repositories::PgRanking::new(accounts.pool().clone());
    let achievements = tor_recommendations::repositories::PgAchievements::new(pool.clone());
    let authoring = PgAuthoring::new(accounts.pool().clone());
    let paid_checkout_enabled = std::env::var("TOR_PAID_CHECKOUT_ENABLED").as_deref() == Ok("1");
    let volume_discount_enabled = paid_checkout_enabled
        && std::env::var("TOR_BATCH_VOLUME_DISCOUNT_ENABLED").as_deref() == Ok("1");
    let checkout = tor_commerce::repositories::checkout::PgCheckout::new(accounts.pool().clone())
        .with_batch_volume_discount(volume_discount_enabled);
    let layer_checkout_enabled =
        paid_checkout_enabled && layer_pages_enabled && layer_checkout_api::configured();
    let swap_browser_enabled = paid_checkout_enabled
        && std::env::var("TOR_DIRECT_SWAP_BROWSER_ENABLED").as_deref() == Ok("1");

    let cover_upload_enabled = storage.is_some();
    let state = AuthState {
        free_content: free_author,
        editorial: crate::editorial_http::display::DisplayRuntime::new(
            tor_ads::repositories::editorial::PgEditorial::new(pool.clone()),
            tor_recommendations::repositories::PgRecommendations::new(pool.clone()),
            Some((accounts.clone(), cookies.clone())),
        ),
        referrals: tor_referrals::repositories::PgReferrals::new(accounts.pool().clone()),
        reset_delivery,
        reset_queue,
        notification_proof_delivery,
        notification_preferences: PgNotificationPreferences::new(pool),
        accounts,
        checkout,
        paid_checkout_enabled,
        layer_checkout_enabled,
        layer_pages_enabled,
        swap_browser_enabled,
        paid_reader_available,
        paid_author_available,
        authoring,
        progress,
        sync,
        bookmarks,
        demand,
        book_follows,
        creator_follows,
        follow_updates,
        reader,
        rankings,
        achievements,
        cookies,
        password_jobs: PasswordJobs::new(4),
        cover_preview_storage: storage,
        cover_upload_enabled,
        age_editor_enabled: crate::product_defaults::enabled("TOR_S020_ACCESS_EDITOR_ENABLED"),
    };
    // Checkout-only installations must still expose an owned purchase receipt
    // after a lost HTTP acknowledgement. The S3-enabled router owns this path
    // when private reading is enabled, so these routes never overlap.
    let checkout_only_purchases = if paid_checkout_enabled && !paid_reader_available {
        purchased_library::router()
    } else {
        Router::new()
    };
    let app = Router::new()
        .merge(admin_entry::routes())
        .merge(checkout_only_purchases)
        .merge(settings_routes::router())
        .merge(surprise_http::router())
        .merge(surprise_admin::router())
        .merge(layer_routes::routes())
        .merge(package_covers::routes())
        .merge(layer_storefront::router())
        .merge(support_bundle::router())
        .merge(referral_routes::router())
        .merge(notifications::router().merge(group_mail::invitations::router()))
        .merge(account_form_http::router())
        .route("/__bp_honeypot/{*trap_name}", get(honeypot::trap))
        .route("/me", get(account_home::show))
        .route("/odmen", get(admin_entry::page))
        .merge(creator_follows::router().merge(creator_finance::router()))
        .route(
            "/me/books/{id}/follow-creator",
            post(book_follow_actions::follow_creator),
        )
        .route("/users/{display_name}", get(public_profile::page))
        .route("/users/by-handle/{handle}", get(public_profile::by_handle))
        .route("/users/{target_user_id}/friend", post(friendship::request))
        .route("/users/{target_user_id}/unfriend", post(friendship::remove))
        .route("/users/{target_user_id}/block", post(friendship::block))
        .merge(admin_mail_routes::router())
        .merge(admin_jobs::router())
        .merge(admin_seo::router())
        .merge(admin_traffic::router())
        .merge(admin_refund_review::router())
        .merge(admin_creator_payouts::router())
        .merge(moderation_books::router())
        .merge(moderation_covers::router())
        .merge(book_project_status::router().merge(book_titles::router()))
        .merge(book_ordinary_deletion::router())
        .merge(book_ownership_finance::router())
        .merge(author_price_defaults::router())
        .merge(author_opening_settings::router())
        .merge(book_related::router().merge(book_origin_metadata::router()))
        .merge(admin_mail_routes::member_routes())
        .route(
            "/me/settings/password",
            get(password_change::page).post(password_change::submit),
        )
        .route("/assets/mentions.js", get(book_comments::mention_script))
        .route(
            "/api/v1/social/mentions/discover",
            get(book_comments::discover_mentions),
        )
        .route("/me/inbox", get(inbox::page))
        .route("/api/v1/me/inbox", get(inbox::api))
        .route(
            "/me/replies/{id}/read-state",
            post(reply_read_state::submit),
        )
        .route("/me/library", get(library_page::my_library))
        .merge(saved_free_chapters::router())
        .route(
            "/me/updates/{id}/read-state",
            post(follow_read_state::submit),
        )
        .route("/me/rankings", get(rankings::page))
        .route(
            "/books/{id}/like",
            get(book_likes::page).post(book_likes::submit),
        )
        .route(
            "/me/books/{id}/rate",
            get(book_stars::page).post(book_stars::submit),
        )
        .route("/read/{id}/text-issues", post(text_issues::submit))
        .route("/me/books/{id}/issues", get(text_issues::author_page))
        .route(
            "/me/books/{id}/issues/{issue_id}/status",
            post(text_issues::change_status),
        )
        .route("/reader/{id}/comments", post(chapter_comments::submit))
        .route(
            "/reader/{id}/thanks",
            get(chapter_thanks::page).post(chapter_thanks::submit),
        )
        .route(
            "/books/{id}/comments",
            get(book_comments::page).post(book_comments::submit),
        )
        .route("/me/rankings/choice", post(rankings::browser_choice))
        .route("/me/rankings/resume", post(rankings::browser_resume))
        .route("/api/v1/me/rankings", get(rankings::api_state))
        .route("/api/v1/me/rankings/choice", post(rankings::api_choice))
        .route("/api/v1/me/rankings/resume", post(rankings::api_resume))
        .route(
            "/me/refunds/swap",
            get(direct_swap_browser::page).post(direct_swap_browser::submit),
        )
        .route("/api/v1/purchases", post(checkout::buy))
        .merge(checkout_browser::router())
        .route("/api/v1/purchases/batch", post(checkout::buy_batch))
        .route(
            "/me/books/{id}/buy-chapters",
            get(batch_checkout_browser::page).post(batch_checkout_browser::submit),
        )
        .route(
            "/api/v1/me/progress/free",
            get(sync_actions::get_free).put(sync_actions::put_free),
        )
        .route(
            "/api/v1/me/progress/purchased",
            get(sync_actions::get_purchased).put(sync_actions::put_purchased),
        )
        .route(
            "/api/v1/me/progress/purchased/complete",
            get(paid_completion::get).post(paid_completion::post),
        )
        .route("/me/library/add/{id}", get(library_actions::show_add))
        .route("/me/books/{id}/follow", post(book_follow_actions::follow))
        .route(
            "/me/books/{id}/unfollow",
            post(book_follow_actions::unfollow),
        )
        .route("/me/library/{id}/save", post(library_actions::browser_add))
        .route(
            "/me/library/{id}/remove",
            post(library_actions::browser_remove),
        )
        .route(
            "/me/library/{id}/preferences",
            post(library_actions::browser_preferences),
        )
        .route("/api/v1/me/library", get(library_actions::api_list))
        .route(
            "/api/v1/me/library/{id}",
            post(library_actions::api_add).delete(library_actions::api_delete),
        )
        .route("/me/stats/continuations", get(continuation_stats::owner))
        .route(
            "/odmen/audience/continuations",
            get(continuation_stats::administrator),
        )
        .route(
            "/me/books",
            get(layer_routes::author_books)
                .post(create_book)
                .layer(DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/me/books/new", get(book_registration_http::new_page))
        .route(
            "/me/books/metadata-preview",
            post(book_metadata_import::preview),
        )
        .route(
            "/me/books/title-suggestions",
            get(book_title_suggestions::find),
        )
        .route(
            "/assets/book-title-suggestions.js",
            get(book_title_suggestions::script),
        )
        .route("/me/books/{id}", get(author_book_page::page))
        .route(
            "/me/books/{id}/registration-status",
            get(author_book_page::registration_status)
                .post(author_book_page::resubmit_registration),
        )
        .route("/me/books/{id}/preview", get(mail_book_previews::page))
        .route("/books/{id}/stats", get(book_stats_http::page))
        .route("/books/{id}/stats/reading", get(book_reading_stats::page))
        .route("/books/{id}/stats/export.csv", get(book_stats_http::export))
        .route(
            "/me/books/{id}/description",
            get(book_description::edit).post(book_description::save),
        )
        .route(
            "/me/books/{id}/settings/sources",
            get(book_sources::edit).post(book_sources::save),
        )
        .route("/me/books/{id}/settings/covers", get(cover_settings))
        .route("/read/{id}", get(private_reader::page))
        .route("/read/{id}/place", post(save_place))
        .route("/read/{id}/complete", post(complete_chapter::complete))
        .route(
            "/read/{id}/want-continuation",
            post(continuation_demand::submit),
        )
        .route("/logout", post(session_security::logout))
        .route("/me/behavior", post(behavior_consent::set_behavior_consent))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(state)
        .merge(chapter_routes)
        .merge(social_routes);
    let app = cover_routes.into_iter().fold(app, Router::merge);
    let app = app
        .merge(crate::recommendation_http::routes(rec_runtime.clone()))
        .merge(audience_routes);
    let app = app.merge(editorial_routes).merge(postbox_routes);
    crate::recommendation_http::instrument(app, Some(rec_runtime))
}

async fn create_book(
    State(state): State<AuthState>,
    headers: HeaderMap,
    guest: Option<axum::Extension<crate::guest_reading_pilot::GuestReadingPilot>>,
    Form(form): Form<NewBookForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    match state.accounts.book_creation_allowed(actor).await {
        Ok(true) => {}
        Ok(false) => return deny(StatusCode::FORBIDDEN),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let Ok(request) = book_registration_http::request(actor, &form) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    if request.creation_settings.guest_reading.mode() != "open"
        && !(state.free_content.is_some() && guest.is_some_and(|scope| scope.0.allows_creation()))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let created = book_registration_http::submit(&state, &headers, actor, &form, &request).await;
    match created {
        Ok(id) => private_response(Redirect::to(&format!("/me/books/{id}")), &[]),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Forbidden) => deny(StatusCode::FORBIDDEN),
        Err(AuthorError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Conflict) => {
            private_response((StatusCode::CONFLICT, author_pages::create_conflict()), &[])
        }
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
async fn cover_settings(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    if !state.cover_upload_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let book = match state.authoring.owned_book(actor, id).await {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let slots = PgCoverSlots::new(state.accounts.pool().clone());
    let latest = match slots.owner_latest_status(id, actor).await {
        Ok(latest) => latest,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let current = match slots.public_variant(id, PublicCoverKind::Main).await {
        Ok(current) => current.is_some(),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let page = author_chapter_pages::cover_settings(&book, &csrf, latest.as_deref(), current);
    let page = book_metadata_import::cover::settings(page, &state, (actor, id), &csrf).await;
    let mut response = private_response(page, &cookies);
    response.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    response
}
async fn save_place(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<SavePlaceForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let chapter = match state
        .reader
        .public_chapter_for_session(id, Some(&digest))
        .await
    {
        Ok(Some(chapter)) if valid_reader_length(&chapter.body_markdown) => chapter,
        Ok(Some(_)) => return deny(StatusCode::PAYLOAD_TOO_LARGE),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if chapter.version_id != form.version_id {
        return deny(StatusCode::CONFLICT);
    }
    let place = ReadingPlace {
        block_index: form.block_index,
        char_offset: form.char_offset,
    };
    let (Ok(chapter_id), Ok(version_id)) = (i64::try_from(id), i64::try_from(form.version_id))
    else {
        return deny(StatusCode::NOT_FOUND);
    };
    match state
        .sync
        .free_source_position(chapter_id, version_id, place)
        .await
    {
        Ok((true, _)) => (),
        Ok(_) => return deny(StatusCode::BAD_REQUEST),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    match state
        .progress
        .save_position_for_session(actor, chapter_id, version_id, place, Some(&digest))
        .await
    {
        Ok(()) => private_response(
            Redirect::to(&format!("/read/{id}#p-{}", place.block_index)),
            &session_security::activity_cookies(&state, &headers).await,
        ),
        Err(ProgressError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(ProgressError::NotFound) => deny(StatusCode::NOT_FOUND),
        Err(ProgressError::StaleVersion) => deny(StatusCode::CONFLICT),
        Err(ProgressError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
