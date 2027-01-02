//! ENOT #1467: account default and owner-only book override for future paid chapters.
pub(super) mod delayed_template;

use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, guest_reading_pilot::GuestReadingPilot, pages};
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
    repositories::postgres::{AccountVolumeDiscount, BookAccessPreferences, BookVolumeDiscount},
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
    access_save: Option<bool>,
    expected_level: Option<String>,
    requested_level: Option<String>,
    age_confirm: Option<bool>,
    guest_revision: Option<i64>,
    guest_read_mode: Option<String>,
    guest_open_through_chapter_no: Option<String>,
    guest_preview_percent: Option<String>,
}

impl PriceForm {
    fn has_access_fields(&self) -> bool {
        self.access_save.is_some()
            || self.expected_level.is_some()
            || self.requested_level.is_some()
            || self.age_confirm.is_some()
            || self.guest_revision.is_some()
            || self.guest_read_mode.is_some()
            || self.guest_open_through_chapter_no.is_some()
            || self.guest_preview_percent.is_some()
    }

    fn access_preferences(
        &self,
        age_enabled: bool,
        guest_admitted: bool,
        price: Option<i64>,
        discount: Option<(i64, Option<i16>)>,
    ) -> Result<BookAccessPreferences<'_>, AuthorError> {
        let age = match (
            self.expected_level.as_deref(),
            self.requested_level.as_deref(),
            self.age_confirm,
        ) {
            (None, None, None) => None,
            (Some(expected), Some(requested), confirm) if age_enabled => {
                Some((expected, requested, confirm == Some(true)))
            }
            (Some(_), Some(_), _) => return Err(AuthorError::Forbidden),
            _ => return Err(AuthorError::Invalid),
        };
        let guest = match (
            self.guest_revision,
            self.guest_read_mode.as_deref(),
            self.guest_open_through_chapter_no.as_deref(),
            self.guest_preview_percent.as_deref(),
        ) {
            (None, None, None, None) => None,
            (Some(revision), Some(mode), Some(cutoff), Some(percent)) => {
                let policy = super::book_registration_http::guest_policy(
                    Some(mode),
                    Some(cutoff),
                    Some(percent),
                )?;
                Some((revision, policy, guest_admitted))
            }
            _ => return Err(AuthorError::Invalid),
        };
        Ok(BookAccessPreferences {
            age,
            guest,
            price: (self.expected_revision, price),
            discount,
        })
    }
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
<form class="auth-form" method="post" action="/me/settings/chapter-price" data-settings-save-form>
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

pub(super) fn book_fields(price: BookChapterPrice, volume: Option<BookVolumeDiscount>) -> String {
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
        r#"<div class="bp-access-group"><input type="hidden" name="expected_revision" value="{revision}">
<label for="book-price-minor">Цена новой платной главы (PC)</label>
<input class="ui-input" id="book-price-minor" name="price_pc" type="text" inputmode="decimal" pattern="[0-9]+([.,][0-9]{{1,2}})?" maxlength="20" value="{value}" placeholder="Наследовать настройку автора">
<p>Настройка автора: {author} PC. Действующее значение: {effective} PC. Пустое поле — наследовать, 0 — не предлагать цену.</p>
{discount}</div>"#,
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
    if form.has_access_fields() {
        return deny(StatusCode::BAD_REQUEST);
    }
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
    pilot: Option<axum::Extension<GuestReadingPilot>>,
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
    if form.access_save == Some(true) {
        let admitted = state.free_content.is_some() && pilot.is_some_and(|p| p.0.allows(id));
        let input = match form.access_preferences(state.age_editor_enabled, admitted, price, volume)
        {
            Ok(input) => input,
            Err(err) => return error(err),
        };
        return match state
            .authoring
            .update_book_access_preferences(actor, &digest, id, input)
            .await
        {
            Ok(()) => private_response(
                Redirect::to(&format!("/me/books/{id}/settings?tab=access")),
                &[],
            ),
            Err(err) => error(err),
        };
    }
    if form.has_access_fields() {
        return deny(StatusCode::BAD_REQUEST);
    }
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
