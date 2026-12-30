//! ENOT #1467: account default and owner-only book override for future paid chapters.
pub(super) mod delayed_template;

use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::post,
    Router,
};
use serde::Deserialize;
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::postgres::{AccountVolumeDiscount, BookVolumeDiscount},
    services::{
        authoring::AuthorError,
        chapter_price_defaults::{AuthorChapterPrice, BookChapterPrice},
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PriceForm {
    expected_revision: i64,
    price_minor: Option<String>,
    price_pc: Option<String>,
    discount_revision: Option<i64>,
    discount_percent: Option<String>,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/me/settings/chapter-price", post(save_account))
        .route(
            "/me/settings/delayed-publication",
            post(delayed_template::save),
        )
        .route("/me/books/{id}/settings/chapter-price", post(save_book))
}

fn error(error: AuthorError) -> Response {
    match error {
        AuthorError::Invalid => deny(StatusCode::BAD_REQUEST),
        AuthorError::Missing => deny(StatusCode::NOT_FOUND),
        AuthorError::Forbidden => deny(StatusCode::FORBIDDEN),
        AuthorError::Conflict => deny(StatusCode::CONFLICT),
        AuthorError::Unavailable => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

fn discount_input(
    scope: &str,
    revision: i64,
    percent: Option<i16>,
    hint: &str,
    required: bool,
) -> String {
    let value = percent.map_or_else(String::new, |value| value.to_string());
    let required = if required { " required" } else { "" };
    format!(
        r#"<input type="hidden" name="discount_revision" value="{revision}">
<label for="{scope}-volume-discount">Скидка за покупку от 10 глав одной книги, %</label>
<input id="{scope}-volume-discount" class="ui-input" name="discount_percent" type="number" min="0" max="99" value="{value}"{required}>
<p>{hint} Цена и скидка сохраняются вместе. Прошлые покупки не меняются.</p>"#,
    )
}

fn submitted_discount(
    form: &PriceForm,
    enabled: bool,
) -> Result<Option<(i64, Option<i16>)>, AuthorError> {
    match (
        enabled,
        form.discount_revision,
        form.discount_percent.as_deref(),
    ) {
        (false, None, None) => Ok(None),
        (true, Some(revision), Some(raw)) if revision >= 0 => {
            if raw.is_empty() {
                return Ok(Some((revision, None)));
            }
            if raw.len() > 2 || !raw.bytes().all(|c| c.is_ascii_digit()) {
                return Err(AuthorError::Invalid);
            }
            let percent = raw.parse::<i16>().map_err(|_| AuthorError::Invalid)?;
            Ok(Some((revision, Some(percent))))
        }
        _ => Err(AuthorError::Invalid),
    }
}

fn submitted_price(form: &PriceForm) -> Result<Option<i64>, AuthorError> {
    if form.price_minor.is_none() && form.price_pc.is_none() {
        return Err(AuthorError::Invalid);
    }
    crate::pc_amount::optional_override(form.price_minor.as_deref(), form.price_pc.as_deref())
}

pub(super) fn account_form(
    price: AuthorChapterPrice,
    volume: Option<AccountVolumeDiscount>,
    csrf: &str,
) -> String {
    let discount = volume.map_or_else(String::new, |value| {
        discount_input(
            "account",
            value.revision,
            Some(value.percent),
            "0 — выключить. Новое значение наследуют книги без своего правила.",
            true,
        )
    });
    format!(
        r#"<section class="book-section-card"><h2>Настройки публикации автора</h2>
<form class="auth-form" method="post" action="/me/settings/chapter-price">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected_revision" value="{revision}">
<label for="account-chapter-price">Цена новой платной главы по умолчанию (PC)</label>
<input class="ui-input" id="account-chapter-price" name="price_pc" type="text" inputmode="decimal" pattern="[0-9]+([.,][0-9]{{1,2}})?" maxlength="20" value="{price}" required>
<p>0 — не предлагать цену. Книги без собственной настройки наследуют это значение.</p>
{discount}<button class="ui-button" type="submit">Сохранить цену автора</button></form></section>"#,
        csrf = pages::escape_html(csrf),
        revision = price.revision,
        price = crate::pc_amount::amount(price.price_minor),
    )
}

pub(super) fn book_form(
    id: i64,
    price: BookChapterPrice,
    volume: Option<BookVolumeDiscount>,
    csrf: &str,
) -> String {
    let discount = volume.map_or_else(String::new, |value| {
        let hint = format!(
            "Пусто — наследовать настройку автора ({}%). 0 — выключить скидку для этой книги.",
            value.account.percent
        );
        discount_input(
            "book",
            value.book_revision,
            value.override_percent,
            &hint,
            false,
        )
    });
    let value = price
        .override_minor
        .map_or_else(String::new, crate::pc_amount::amount);
    format!(
        r#"<section class="book-section-card"><h2>Цена новой платной главы</h2>
<form class="auth-form" method="post" action="/me/books/{id}/settings/chapter-price">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected_revision" value="{revision}">
<label for="book-price-minor">Собственная цена (PC)</label>
<input class="ui-input" id="book-price-minor" name="price_pc" type="text" inputmode="decimal" pattern="[0-9]+([.,][0-9]{{1,2}})?" maxlength="20" value="{value}" placeholder="Наследовать настройку автора">
<p>Настройка автора: {author} PC. Действующее значение: {effective} PC. Пустое поле — наследовать, 0 — не предлагать цену.</p>
{discount}<button class="ui-button" type="submit">Сохранить цену книги</button></form></section>"#,
        csrf = pages::escape_html(csrf),
        revision = price.revision,
        author = crate::pc_amount::amount(price.author_minor),
        effective = crate::pc_amount::amount(price.effective_minor()),
    )
}

async fn save_account(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<PriceForm>,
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
    let digest = session_token_digest(&token);
    let Ok(Some(price)) = submitted_price(&form) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let volume = match submitted_discount(&form, state.checkout.batch_volume_discount_enabled()) {
        Ok(value) => value,
        Err(err) => return error(err),
    };
    let saved = match volume {
        Some((revision, Some(percent))) => {
            state
                .authoring
                .update_account_price_and_volume(
                    actor,
                    &digest,
                    (form.expected_revision, revision),
                    price,
                    percent,
                )
                .await
        }
        Some((_, None)) => return error(AuthorError::Invalid),
        None => state
            .authoring
            .update_author_chapter_price_default(actor, &digest, form.expected_revision, price)
            .await
            .map(|_| ()),
    };
    match saved {
        Ok(_) => private_response(Redirect::to("/me/settings"), &[]),
        Err(err) => error(err),
    }
}

async fn save_book(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<PriceForm>,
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
    let digest = session_token_digest(&token);
    let price = match submitted_price(&form) {
        Ok(price) => price,
        Err(err) => return error(err),
    };
    let volume = match submitted_discount(&form, state.checkout.batch_volume_discount_enabled()) {
        Ok(value) => value,
        Err(err) => return error(err),
    };
    let saved = match volume {
        Some((revision, percent)) => {
            state
                .authoring
                .update_book_price_and_volume(
                    actor,
                    &digest,
                    id,
                    (form.expected_revision, revision),
                    price,
                    percent,
                )
                .await
        }
        None => state
            .authoring
            .update_owned_chapter_price_default(actor, &digest, id, form.expected_revision, price)
            .await
            .map(|_| ()),
    };
    match saved {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings#bp-access")),
            &[],
        ),
        Err(err) => error(err),
    }
}
