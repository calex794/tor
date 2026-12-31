//! Authenticated, bounded public title suggestions on the new-book form.
use super::{deny, session_user, AuthState};
use crate::auth_cookies::private_response;
use crate::author_pages;
use axum::http::HeaderValue;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use tor_books::repositories::postgres::AuthorDelayedTemplate;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HintQuery {
    language: String,
    title: Option<String>,
    original: Option<String>,
    alt1: Option<String>,
    alt2: Option<String>,
    alt3: Option<String>,
}
#[derive(Serialize)]
struct Item {
    id: i64,
    title: String,
    language: String,
}
#[derive(Serialize)]
struct Results {
    items: Vec<Item>,
}

pub(super) async fn find(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<HintQuery>,
) -> Response {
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
    let names = [
        query.title.as_deref().unwrap_or(""),
        query.original.as_deref().unwrap_or(""),
        query.alt1.as_deref().unwrap_or(""),
        query.alt2.as_deref().unwrap_or(""),
        query.alt3.as_deref().unwrap_or(""),
    ];
    match state
        .authoring
        .public_title_suggestions(&query.language, &names)
        .await
    {
        Ok(items) => private_response(
            Json(Results {
                items: items
                    .into_iter()
                    .map(|item| Item {
                        id: item.id,
                        title: item.title,
                        language: item.language,
                    })
                    .collect(),
            }),
            &[],
        ),
        Err(tor_books::services::authoring::AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

pub(super) async fn script() -> Response {
    (
        [
            ("content-type", "text/javascript; charset=utf-8"),
            ("cache-control", "public, max-age=300"),
            ("x-content-type-options", "nosniff"),
        ],
        concat!(
            include_str!("../../assets/book_title_suggestions.js"),
            "\n",
            include_str!("../../assets/new_book_cover.js"),
        ),
    )
        .into_response()
}

/// This page alone is permitted the first-party suggestion script and API.
pub(super) fn registration_page(
    csrf: &str,
    key: &str,
    teams: &[(i64, String)],
    cookies: &[String],
    author_price_minor: i64,
    author_volume_percent: Option<i16>,
    templates: (
        Option<&AuthorDelayedTemplate>,
        Option<(i64, tor_books::repositories::postgres::PaidOpeningCadence)>,
        bool,
        bool,
    ),
) -> Response {
    let (template, opening, guest_reading, cover_enabled) = templates;
    let mut html = author_pages::new_book_with_guest_reading(csrf, key, teams, guest_reading);
    html.0 = html.0.replace(
        "<!--BOOK_METADATA_IMPORT-->",
        &super::book_metadata_import::panel(cover_enabled),
    );
    html.0 = html.0.replace(
        "<!--AUTHOR_DEFAULT_CHAPTER_PRICE-->",
        &crate::pc_amount::amount(author_price_minor),
    );
    let volume = author_volume_percent.map_or_else(String::new, |percent| {
        format!(
            r#"<label for="book-volume-override">Скидка за покупку от 10 глав одной книги, %</label>
<input id="book-volume-override" class="ui-input" name="batch_discount_override_percent" type="number" min="0" max="99" placeholder="Наследовать настройку автора">
<p>Пусто — наследовать настройку автора ({percent}%). 0 — выключить скидку для этой книги. Создание черновика не запускает продажи.</p>"#,
        )
    });
    html.0 = html
        .0
        .replace("<!--AUTHOR_VOLUME_DISCOUNT_CHOICE-->", &volume);
    let choice = template.map_or_else(String::new, |template| {
        format!(
            r#"<label class="author-editor__field is-wide author-editor__check">
<input type="checkbox" name="schedule_template_revision" value="{revision}">
Использовать личный шаблон: каждые {days} дн., {times} по Москве
</label><p>Если выбран шаблон, оставьте собственные интервал, число глав и время пустыми. Публикация включается только отдельной отметкой выше.</p>"#,
            revision = template.revision,
            days = template.interval_days,
            times = crate::pages::escape_html(&template.publication_times.join(", ")),
        )
    });
    html.0 = html
        .0
        .replace("<!--AUTHOR_DELAYED_TEMPLATE_CHOICE-->", &choice);
    html.0 = html.0.replace(
        "<!--AUTHOR_OPENING_TEMPLATE-->",
        &super::author_opening_settings::template_summary(opening),
    );
    let mut response = private_response(html, cookies);
    response.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_static(if cover_enabled {
            "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self'; img-src 'self' blob:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
        } else {
            "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
        }),
    );
    response
}
