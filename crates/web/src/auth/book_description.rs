//! S020: authenticated active Book members may edit annotations.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Html, Redirect, Response},
};
use serde::Deserialize;
use tor_books::{repositories::postgres::ManagedBookDescription, services::authoring::AuthorError};

#[derive(Deserialize)]
pub(super) struct DescriptionForm {
    description: String,
    csrf_token: Option<String>,
}

pub(super) fn fields(book: &ManagedBookDescription) -> String {
    format!(
        r#"<div class="book-description-meta"><label for="book-description">Описание</label>
        <span id="book-description-count" class="book-description-count">до 4 000 символов</span></div>
        <textarea class="ui-textarea" id="book-description" name="description" rows="12" maxlength="4000" aria-describedby="book-description-count">{}</textarea>"#,
        pages::escape_html(&book.description),
    )
}

pub(super) fn main_fields(book: &ManagedBookDescription) -> String {
    format!(
        r#"<input type="hidden" name="description_fingerprint" value="{}">{}"#,
        book.fingerprint(),
        fields(book),
    )
}

fn form(book_id: i64, book: &ManagedBookDescription, csrf: &str) -> String {
    format!(
        r#"<form class="auth-form" method="post" action="/me/books/{book_id}/description">
        <input type="hidden" name="csrf_token" value="{}">{}
        <div class="ui-form-actions"><button class="ui-button ui-button--primary" type="submit">Сохранить описание</button>
        <button type="reset" class="ui-button ui-button--ghost">Отменить изменения</button></div></form>"#,
        pages::escape_html(csrf),
        fields(book),
    )
}

fn render(book_id: i64, book: &ManagedBookDescription, csrf: &str) -> Html<String> {
    let fields = form(book_id, book, csrf);
    let content = format!(
        r#"<header class="ui-page-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title">Описание книги</h1><p class="ui-page-header__text">{}</p></div>
        <a class="ui-button ui-button--ghost" href="/me/books/{book_id}/settings">Свойства книги</a></header>
        <div class="author-editor__panel">{fields}</div>"#,
        pages::escape_html(&book.title),
    );
    pages::private_account_layout(
        "Описание книги",
        "Редактирование описания.",
        &pages::account_workspace(
            &format!("/me/books/{book_id}/description"),
            csrf,
            "author-workspace author-editor",
            &content,
        ),
    )
}

/// Enable the existing local UI script for explicitly selected editors.
/// Blob previews remain restricted to pages with the active cover editor.
pub(super) fn with_description_counter(mut response: Response, has_cover: bool) -> Response {
    let policy = if has_cover {
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
    } else {
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
    };
    response
        .headers_mut()
        .insert("content-security-policy", HeaderValue::from_static(policy));
    response
}

pub(super) async fn edit(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(id)) => id,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let book = match state
        .authoring
        .manageable_book_description(actor, book_id)
        .await
    {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    with_description_counter(
        private_response(render(book_id, &book, &csrf), &cookies),
        false,
    )
}

pub(super) async fn save(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<DescriptionForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(id)) => id,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    match state
        .authoring
        .update_book_description(actor, book_id, &form.description)
        .await
    {
        Ok(()) => private_response(Redirect::to(&format!("/me/books/{book_id}/settings")), &[]),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Forbidden) => deny(StatusCode::FORBIDDEN),
        Err(AuthorError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s020_description_editor_escapes_html_and_links_to_member_settings() {
        let book = ManagedBookDescription {
            title: "<script>bad</script>".to_owned(),
            description: "<img src=x onerror=alert(1)>".to_owned(),
        };
        let html = render(52, &book, "csrf").0;
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;img"));
        assert!(!html.contains("<img"));
        assert!(html.contains("/me/books/52/settings"));
        assert!(!html.contains("name=\"visibility\""));
        assert!(html.contains("class=\"ui-textarea\" id=\"book-description\""));
        assert!(html.contains("class=\"ui-form-actions\""));
        assert!(html.contains(r#"for="book-description">Описание</label>"#));
        assert!(html.contains(r#"aria-describedby="book-description-count""#));
        assert!(html.contains("Сохранить описание"));
        assert!(!html.contains("Аннотация"));
        let response = with_description_counter(private_response(StatusCode::OK, &[]), false);
        let csp = response.headers()["content-security-policy"]
            .to_str()
            .unwrap();
        assert!(csp.contains("script-src 'self'"));
        assert!(csp.contains("frame-ancestors 'none'"));
        assert!(!csp.contains("blob:"));
        assert!(!csp.contains("unsafe-inline"));
    }
}
