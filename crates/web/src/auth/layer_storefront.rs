//! D-05 reader-facing Layer pages. No alternate right to protected chapters.
use super::{deny, layer_checkout_api, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{rejection::FormRejection, DefaultBodyLimit, Form, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use tor_accounts::services::security::{generate_session_token, session_token_digest};
use tor_commerce::{
    domain::layers::LayerError,
    repositories::{
        layer_feedback::{FeedbackError, PgLayerFeedback},
        layer_storefront,
    },
};

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/me/library/layers", get(my_terms))
        .route("/layers/{layer_id}", get(page))
        .route(
            "/layers/{layer_id}/feedback",
            post(feedback_form).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/layers/{layer_id}/purchase",
            post(buy_form).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route(
            "/api/v1/layers/{layer_id}/purchase",
            post(layer_checkout_api::buy),
        )
}

#[derive(Default, Deserialize)]
pub(super) struct PageQuery {
    purchased: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PurchaseForm {
    csrf_token: String,
    idempotency_key: String,
    expected_offer_id: String,
    expected_version_id: String,
    expected_price_minor: i64,
    confirm: Option<String>,
}

pub(super) async fn page(
    State(state): State<AuthState>,
    Path(layer_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    if !state.layer_pages_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
    let Ok(layer) = layer_checkout_api::positive(&layer_id) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let actor = match session_user(&state, &headers).await {
        Ok(actor) => actor,
        Err(status) => return deny(status),
    };
    let offer = match layer_storefront::storefront(state.accounts.pool(), layer.get(), actor).await
    {
        Ok(Some(offer)) => offer,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let should_offer = state.layer_checkout_enabled
        && actor.is_some()
        && actor != Some(offer.owner_id)
        && offer.public_book_count > 0
        && !offer.has_lifetime_access;
    let digest = state
        .cookies
        .session_token(&headers)
        .map(|token| session_token_digest(&token));
    let feedback = PgLayerFeedback::new(state.accounts.pool().clone())
        .read_public(layer.get(), digest.as_ref())
        .await
        .ok();
    let can_post = actor.is_some() && feedback.as_ref().is_some_and(|row| row.can_post);
    let feedback_key = can_post.then(generate_session_token);
    let (csrf, cookies) = if should_offer || can_post {
        let (token, cookies) = state.cookies.csrf_for_page(&headers);
        (Some(token), cookies)
    } else {
        (None, Vec::new())
    };
    let key = should_offer.then(generate_session_token);
    let purchased = query.purchased.as_deref() == Some("1") && offer.has_access;
    private_response(
        pages::layer_offer_page(
            &offer,
            actor,
            csrf.as_deref(),
            key.as_deref(),
            purchased,
            state.layer_checkout_enabled,
            feedback
                .as_ref()
                .map(|row| (row, feedback_key.as_deref().unwrap_or(""))),
        ),
        &cookies,
    )
}

async fn my_terms(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    if !state.layer_pages_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let (terms, counts) = tokio::join!(
        layer_storefront::purchased_terms(actor, state.accounts.pool()),
        tokio::time::timeout(
            std::time::Duration::from_millis(200),
            state.bookmarks.navigation_counts(actor, &digest)
        ),
    );
    let counts = counts.ok().and_then(Result::ok).flatten();
    match terms {
        // A Layer term gets a read link only while the existing private S3
        // reader has been explicitly configured; no public content fallback.
        Ok(terms) => {
            let reader_enabled = state.paid_reader_available
                && std::env::var("TOR_LAYER_READER_ENABLED").as_deref() == Ok("1");
            let free_archive_enabled = cfg!(feature = "s3-free")
                && state.free_content.is_some()
                && std::env::var("TOR_LAYER_FREE_ARCHIVE_ENABLED").as_deref() == Ok("1");
            let pack_archive_enabled = free_archive_enabled
                && std::env::var("TOR_FREE_PACK_READER_ENABLED").as_deref() == Ok("1");
            let mut page = pages::purchased_layers_page(
                &terms,
                reader_enabled,
                free_archive_enabled,
                pack_archive_enabled,
                (state.paid_reader_available, counts.as_ref()),
            );
            super::library_page::apply_private_library_theme(&mut page.0, &headers);
            private_response(page, &[])
        }
        Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

fn failure(error: LayerError, layer: i64) -> Response {
    let (title, message) = match error {
        LayerError::InsufficientFunds => (
            "Недостаточно средств",
            "Пополните кошелёк и повторите покупку.",
        ),
        LayerError::StaleOffer => (
            "Условия пакета изменились",
            "Проверьте состав и цену на странице пакета перед покупкой.",
        ),
        LayerError::ReplayConflict => (
            "Повтор покупки отклонён",
            "Другая операция уже использовала этот ключ покупки. Обновите страницу.",
        ),
        LayerError::Inaccessible => ("Пакет недоступен", "Этот пакет сейчас нельзя приобрести."),
        LayerError::Unavailable => (
            "Покупка временно недоступна",
            "Проверьте историю покупок перед повторной попыткой.",
        ),
        LayerError::Invalid => (
            "Проверьте условия покупки",
            "Форма покупки устарела или заполнена неверно. Обновите страницу.",
        ),
    };
    private_response(
        (
            layer_checkout_api::layer_status(error),
            pages::layer_purchase_error(title, message, layer),
        ),
        &[],
    )
}

pub(super) async fn buy_form(
    State(state): State<AuthState>,
    Path(layer_id): Path<String>,
    headers: HeaderMap,
    form: Result<Form<PurchaseForm>, FormRejection>,
) -> Response {
    if !state.layer_pages_enabled || !state.layer_checkout_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
    let Ok(layer) = layer_checkout_api::positive(&layer_id) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    // Native HTML POSTs are money-changing operations: require explicit
    // trusted Origin, checked CSRF cookie and a human-confirmed exact price.
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
        != Some(state.cookies.origin.as_str())
        || !state.cookies.same_origin(&headers)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let Ok(Form(form)) = form else {
        return failure(LayerError::Invalid, layer.get());
    };
    if !state.cookies.valid_csrf(&headers, &form.csrf_token) {
        return deny(StatusCode::FORBIDDEN);
    }
    if form.confirm.as_deref() != Some("1") {
        return failure(LayerError::Invalid, layer.get());
    }
    match layer_checkout_api::charge(
        &state,
        actor,
        &layer_id,
        &form.expected_offer_id,
        &form.expected_version_id,
        form.expected_price_minor,
        &form.idempotency_key,
    )
    .await
    {
        Ok(_) => private_response(
            Redirect::to(&format!("/layers/{layer_id}?purchased=1")),
            &[],
        ),
        Err(error) => failure(error, layer.get()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FeedbackForm {
    csrf_token: String,
    action: String,
    score: Option<i16>,
    body: Option<String>,
    request_key: Option<String>,
    comment_id: Option<i64>,
}

pub(super) async fn feedback_form(
    State(state): State<AuthState>,
    Path(layer_id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<FeedbackForm>,
) -> Response {
    if !state.layer_pages_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
    let Ok(layer) = layer_checkout_api::positive(&layer_id) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
        != Some(state.cookies.origin.as_str())
        || !state.cookies.same_origin(&headers)
        || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let repo = PgLayerFeedback::new(state.accounts.pool().clone());
    let result = match (
        form.action.as_str(),
        form.score,
        form.body.as_deref(),
        form.request_key.as_deref(),
        form.comment_id,
    ) {
        ("rate", Some(score), None, None, None) => {
            repo.save_rating(actor, &digest, layer.get(), score).await
        }
        ("comment", None, Some(body), Some(key), None) => repo
            .add_comment(actor, &digest, layer.get(), body, key)
            .await
            .map(|_| ()),
        ("delete", None, None, None, Some(comment)) => {
            repo.delete_comment(actor, &digest, layer.get(), comment)
                .await
        }
        _ => Err(FeedbackError::Invalid),
    };
    match result {
        Ok(()) => private_response(
            Redirect::to(&format!("/layers/{}#layer-feedback", layer.get())),
            &[],
        ),
        Err(error) => deny(match error {
            FeedbackError::Invalid => StatusCode::BAD_REQUEST,
            FeedbackError::NotFound => StatusCode::NOT_FOUND,
            FeedbackError::Conflict => StatusCode::CONFLICT,
            FeedbackError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            FeedbackError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }),
    }
}
