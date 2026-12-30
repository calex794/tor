//! S020/P0: age-tier settings are available by default to authorized owners.
//! An explicit emergency stop remains; B enforces monotonic transitions.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::fmt::Write as _;
use tor_books::{repositories::postgres::ManagedBookAccessLevel, services::authoring::AuthorError};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AccessForm {
    expected_level: String,
    requested_level: String,
    csrf_token: Option<String>,
    return_to_properties: Option<bool>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route("/me/books/{id}/settings/access-level", get(edit).post(save))
}

/// Reuse the same authorized monotonic editor in the unified access pane.
pub(super) fn form(
    book_id: i64,
    book: &ManagedBookAccessLevel,
    csrf: &str,
    inline: bool,
) -> String {
    if let Some(current) = book.level.as_deref() {
        let tiers = [
            ("basic", "Без возрастных ограничений"),
            ("adult", "18+"),
            ("pro_adult", "21+"),
        ];
        let index = tiers.iter().position(|(tier, _)| *tier == current);
        if let Some(index) = index {
            let mut choices = String::new();
            for (value, label) in tiers.iter().skip(index) {
                let selected = if *value == current { " selected" } else { "" };
                write!(
                    choices,
                    "<option value=\"{value}\"{selected}>{label}</option>"
                )
                .expect("String");
            }
            let (class, label, extra, note, button) = if inline {
                (
                    "auth-form bp-access-form",
                    "Возрастное ограничение",
                    r#"<input type="hidden" name="return_to_properties" value="true">"#,
                    "<p>Уровень можно только повысить. Для перехода на 21+ нужен личный допуск.</p>",
                    r#"<button class="ui-button" type="submit" aria-label="Сохранить возрастное ограничение">Сохранить</button>"#,
                )
            } else {
                (
                    "auth-form",
                    "Возрастной уровень книги",
                    "",
                    "",
                    r#"<button class="button" type="submit">Повысить уровень</button>"#,
                )
            };
            format!(
                r#"<form class="{class}" method="post"
                       action="/me/books/{book_id}/settings/access-level">
                    <input type="hidden" name="csrf_token" value="{}">
                    <input type="hidden" name="expected_level" value="{current}">
                    {extra}<label for="book-age-tier">{label}</label>
                    <select class="ui-select" id="book-age-tier" name="requested_level">{choices}</select>
                    {note}{button}
                    </form>"#,
                pages::escape_html(csrf),
            )
        } else {
            String::from("<p>Неизвестный уровень: изменение заблокировано.</p>")
        }
    } else {
        String::from(
            "<p>Неаттестованный уровень старой книги. Назначать basic автоматически запрещено.</p>",
        )
    }
}

fn render(book_id: i64, book: &ManagedBookAccessLevel, csrf: &str) -> Html<String> {
    let editor = form(book_id, book, csrf, false);
    let content = format!(
        r#"<div class="author-editor__panel">
           <h1>Возрастной уровень книги «{}»</h1>
           <p>Уровень разрешено только повышать. Для первого перехода на 21+
           требуется действующий личный допуск. Покупки, публикация и редакционный
           статус остаются без изменений.</p>
           {editor}
           <p><a href="/me/books/{book_id}/settings">Все настройки книги</a></p>
           </div>"#,
        pages::escape_html(&book.title),
    );
    pages::private_account_layout(
        "Возрастной уровень книги",
        "Настройки защиты доступа 18+/21+.",
        &pages::account_workspace(
            &format!("/me/books/{book_id}/settings/access-level"),
            csrf,
            "author-workspace author-editor",
            &content,
        ),
    )
}

pub(super) async fn edit(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    if !state.age_editor_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let book = match state.authoring.manageable_access_level(actor, id).await {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(render(id, &book, &csrf), &cookies)
}

pub(super) async fn save(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<AccessForm>,
) -> Response {
    if !state.age_editor_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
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
    match state
        .authoring
        .verified_upgrade_book_access_level(actor, id, &form.expected_level, &form.requested_level)
        .await
    {
        Ok(()) => {
            let destination = if form.return_to_properties == Some(true) {
                format!("/me/books/{id}/settings?tab=access")
            } else {
                format!("/me/books/{id}/settings/access-level")
            };
            private_response(Redirect::to(&destination), &[])
        }
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Missing | AuthorError::Forbidden) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s020_age_editor_is_monotonic_escaped_and_unknown_tier_read_only() {
        let basic = ManagedBookAccessLevel {
            title: "<script>alert(1)</script>".to_owned(),
            level: Some("basic".to_owned()),
        };
        let inline = form(42, &basic, "csrf", true);
        assert!(inline.contains(r#"name="return_to_properties" value="true""#));
        assert!(inline.contains("Возрастное ограничение"));
        assert!(inline.contains(">Сохранить</button>"));
        assert!(inline.contains("Уровень можно только повысить"));
        let html = render(42, &basic, "csrf").0;
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("name=\"expected_level\" value=\"basic\""));
        assert!(html.contains("name=\"csrf_token\" value=\"csrf\""));
        assert!(html.contains("value=\"adult\""));
        assert!(html.contains("value=\"pro_adult\""));
        assert!(!html.contains("name=\"visibility\""));
        let adult = ManagedBookAccessLevel {
            level: Some("adult".to_owned()),
            ..basic
        };
        let html = render(42, &adult, "csrf").0;
        assert!(!html.contains("value=\"basic\""));
        assert!(html.contains("value=\"pro_adult\""));
        let unknown = ManagedBookAccessLevel {
            level: None,
            ..adult
        };
        let html = render(42, &unknown, "csrf").0;
        // No mutation form belongs in the read-only editor or its sidebar.
        // The verified-session header is rendered independently in live HTTP.
        assert_eq!(html.matches("method=\"post\"").count(), 0);
        assert!(!html.contains("action=\"/logout\""));
        let (_, editor) = html.split_once("<div class=\"account-main\">").unwrap();
        assert!(!editor.contains("method=\"post\""));
        assert!(!editor.contains("action=\"/me/books/42/settings/access-level\""));
    }
}
