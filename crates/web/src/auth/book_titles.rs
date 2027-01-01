//! S020 active Book-member names editor: primary, original and three alternatives.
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
use tor_books::{repositories::postgres::OwnedBookTitles, services::authoring::AuthorError};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TitlesForm {
    title: String,
    original_title: String,
    alt_title_1: String,
    alt_title_2: String,
    alt_title_3: String,
    expected_revision: i64,
    csrf_token: Option<String>,
    description: Option<String>,
    description_fingerprint: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route("/me/books/{id}/settings/titles", get(edit).post(save))
}

pub(super) fn fields(book: &OwnedBookTitles) -> String {
    let alt = |index: usize| book.alternatives.get(index).map_or("", String::as_str);
    format!(
        r#"<input type="hidden" name="expected_revision" value="{}">
        <label for="s020-title">Основное название</label>
        <input id="s020-title" name="title" maxlength="200" required value="{}">
        <label for="s020-original">Оригинальное название</label>
        <input id="s020-original" name="original_title" maxlength="200" value="{}">
        <label for="s020-alt1">Альтернативное название 1 (например, английское)</label>
        <input id="s020-alt1" name="alt_title_1" maxlength="200" value="{}">
        <label for="s020-alt2">Альтернативное название 2</label>
        <input id="s020-alt2" name="alt_title_2" maxlength="200" value="{}">
        <label for="s020-alt3">Альтернативное название 3</label>
        <input id="s020-alt3" name="alt_title_3" maxlength="200" value="{}">
        "#,
        book.revision,
        pages::escape_html(&book.title),
        pages::escape_html(&book.original_title),
        pages::escape_html(alt(0)),
        pages::escape_html(alt(1)),
        pages::escape_html(alt(2)),
    )
}

/// V8 compact labelled fields, retaining the same protected POST contract.
pub(super) fn property_fields(book: &OwnedBookTitles) -> String {
    let alt = |index: usize| book.alternatives.get(index).map_or("", String::as_str);
    let mut html = format!(
        r#"<input type="hidden" name="expected_revision" value="{}">"#,
        book.revision
    );
    for (id, name, label, value, required) in [
        (
            "s020-title",
            "title",
            "Основное название",
            book.title.as_str(),
            " required",
        ),
        (
            "s020-original",
            "original_title",
            "Оригинальное название",
            book.original_title.as_str(),
            "",
        ),
        (
            "s020-alt1",
            "alt_title_1",
            "Альтернативное название 1 (английское)",
            alt(0),
            "",
        ),
        (
            "s020-alt2",
            "alt_title_2",
            "Альтернативное название 2",
            alt(1),
            "",
        ),
        (
            "s020-alt3",
            "alt_title_3",
            "Альтернативное название 3",
            alt(2),
            "",
        ),
    ] {
        html.push_str(&format!(
            r#"<label class="bp-float-field"><input class="ui-input" id="{id}" name="{name}" maxlength="200" placeholder=" "{required} value="{}"><span>{label}</span></label>"#,
            pages::escape_html(value),
        ));
    }
    html
}

pub(super) fn form(id: i64, book: &OwnedBookTitles, csrf: &str) -> String {
    format!(
        r#"<form class="auth-form" method="post" action="/me/books/{id}/settings/titles">
        <input type="hidden" name="csrf_token" value="{}">{}
        <div class="ui-form-actions"><button class="ui-button" type="submit">Сохранить названия</button>
        <button type="reset" class="ui-button ui-button--ghost">Отменить изменения</button></div></form>"#,
        pages::escape_html(csrf),
        fields(book),
    )
}

/// Common property editor title and return action, including chapter tools.
pub(super) fn settings_header(id: i64, heading: &str, subtitle: &str) -> String {
    format!(
        r#"<header class="ui-page-header ui-page-header--stackable">
        <div class="ui-page-header__content"><h1 class="ui-page-header__title">{}</h1>
        <p class="ui-page-header__text">{}</p></div>
        <div class="ui-page-header__actions">
        <a class="ui-button ui-button--ghost" href="/me/books/{id}/settings">Свойства книги</a>
        </div></header>"#,
        pages::escape_html(heading),
        pages::escape_html(subtitle),
    )
}

fn render(id: i64, book: &OwnedBookTitles, csrf: &str) -> Html<String> {
    let fields = form(id, book, csrf);
    let header = settings_header(id, "Названия книги", &book.title);
    let content = format!(
        r#"{header}<div class="author-editor__panel">
        <p class="author-editor__hint">При сохранении мы проверяем основное, оригинальное и альтернативные названия независимо от языка перевода.
        При совпадении с чужой закрытой книгой её данные останутся скрыты.</p>
        {fields}</div>"#,
    );
    pages::private_account_layout(
        "Названия книги",
        "Редактирование названий.",
        &pages::account_workspace(
            &format!("/me/books/{id}/settings/titles"),
            csrf,
            "author-workspace author-editor book-property-editor",
            &content,
        ),
    )
}

pub(super) async fn edit(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let book = match state.authoring.owned_book_titles(actor, id).await {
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
    Form(form): Form<TitlesForm>,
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
    let names = (
        form.title.as_str(),
        form.original_title.as_str(),
        [
            form.alt_title_1.as_str(),
            form.alt_title_2.as_str(),
            form.alt_title_3.as_str(),
        ],
    );
    let saved = match (
        form.description_fingerprint.as_deref(),
        form.description.as_deref(),
    ) {
        (Some(expected), Some(description)) => {
            state
                .authoring
                .update_book_main_properties(
                    actor,
                    id,
                    form.expected_revision,
                    names,
                    (expected, description),
                )
                .await
        }
        (None, None) => {
            state
                .authoring
                .update_book_titles(actor, id, form.expected_revision, names.0, names.1, names.2)
                .await
        }
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    match saved {
        Ok(_) => private_response(Redirect::to(&format!("/me/books/{id}/settings")), &[]),
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Missing | AuthorError::Forbidden) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn s020_names_form_escapes_injection_and_keeps_purchases_untouched() {
        let b = OwnedBookTitles {
            title: "<script>bad</script>".into(),
            original_title: "修仙之路".into(),
            alternatives: vec!["<img onerror=alert(1)>".into()],
            revision: 3,
        };
        let html = render(42, &b, "csrf").0;
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>bad</script>"));
        assert!(html.contains("&lt;img"));
        assert!(html.contains("независимо от языка перевода"));
        assert!(!html.contains("с тем же языком перевода"));
        assert!(html.contains(r#"href="/me/books/42/settings">Свойства книги"#));
        assert!(html.contains("name=\"expected_revision\" value=\"3\""));
        assert!(!html.contains("name=\"visibility\""));
        assert!(!html.contains("name=\"access_level\""));
    }
}
