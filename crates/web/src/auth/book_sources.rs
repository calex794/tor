//! S020: active Book member editor of original and optional source links.
use super::{book_titles::settings_header, deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, Redirect, Response},
};
use serde::Deserialize;
use tor_books::{repositories::postgres::ManagedBookSourceLinks, services::authoring::AuthorError};

#[derive(Deserialize)]
pub(super) struct EditSourcesForm {
    source_url: String,
    extra_source_1: String,
    extra_source_2: String,
    expected_revision: i64,
    csrf_token: Option<String>,
}

pub(super) fn fields(book: &ManagedBookSourceLinks, revision_field: &str) -> String {
    let extra1 = book.extra.first().map_or("", String::as_str);
    let extra2 = book.extra.get(1).map_or("", String::as_str);
    format!(
        r#"<input type="hidden" name="{revision_field}" value="{}">
        <label for="source-original">Ссылка на оригинал</label>
        <input id="source-original" name="source_url" type="url" maxlength="512" value="{}">
        <label for="source-extra-1">Дополнительная ссылка на произведение</label>
        <input id="source-extra-1" name="extra_source_1" type="url" maxlength="512" value="{}">
        <label for="source-extra-2">Ещё одна ссылка</label>
        <input id="source-extra-2" name="extra_source_2" type="url" maxlength="512" value="{}">
        <p>Чтобы удалить дополнительную ссылку, очистите её поле. При конфликте с другой книгой изменения не сохраняются.</p>
        "#,
        book.revision,
        pages::escape_html(&book.primary),
        pages::escape_html(extra1),
        pages::escape_html(extra2),
    )
}

pub(super) fn property_fields(book: &ManagedBookSourceLinks) -> String {
    format!(
        r#"<input type="hidden" name="source_revision" value="{}">
        <label class="bp-float-field"><input class="ui-input" id="source-original" name="source_url" type="url" maxlength="512" placeholder=" " value="{}"><span>Ссылка на оригинал</span></label>
        <label class="bp-float-field"><input class="ui-input" id="source-extra-1" name="extra_source_1" type="url" maxlength="512" placeholder=" " value="{}"><span>Дополнительная ссылка на произведение</span></label>
        <label class="bp-float-field"><input class="ui-input" id="source-extra-2" name="extra_source_2" type="url" maxlength="512" placeholder=" " value="{}"><span>Ещё одна ссылка</span></label>
        <p>Чтобы удалить дополнительную ссылку, очистите её поле. При конфликте с другой книгой изменения не сохраняются.</p>"#,
        book.revision,
        pages::escape_html(&book.primary),
        pages::escape_html(book.extra.first().map_or("", String::as_str)),
        pages::escape_html(book.extra.get(1).map_or("", String::as_str)),
    )
}

fn form(book_id: i64, book: &ManagedBookSourceLinks, csrf: &str) -> String {
    format!(
        r#"<form class="auth-form" method="post" action="/me/books/{book_id}/settings/sources">
        <input type="hidden" name="csrf_token" value="{}">{}
        <div class="ui-form-actions"><button class="ui-button" type="submit">Сохранить ссылки</button>
        <button type="reset" class="ui-button ui-button--ghost">Отменить изменения</button></div></form>"#,
        pages::escape_html(csrf),
        fields(book, "expected_revision"),
    )
}

fn render(book_id: i64, book: &ManagedBookSourceLinks, csrf: &str) -> Html<String> {
    let header = settings_header(book_id, "Ссылки на книгу", &book.title);
    let fields = form(book_id, book, csrf);
    let content = format!(
        r#"{header}<div class="author-editor__panel">
        <p>Укажите первоисточник на языке автора и, при необходимости, ссылки на перевод или зеркало. Разрешены ссылки с разных сайтов.</p>
        {fields}</div>"#
    );
    pages::private_account_layout(
        "Ссылки книги",
        "Редактирование известных источников книги.",
        &pages::account_workspace(
            &format!("/me/books/{book_id}/settings/sources"),
            csrf,
            "author-workspace author-editor book-property-editor",
            &content,
        ),
    )
}

fn problem(book_id: i64, code: StatusCode) -> Response {
    let (title, explanation) = if code == StatusCode::CONFLICT {
        (
            "Ссылки не сохранены",
            "Эта ссылка уже используется другой книгой либо данные изменились в другой вкладке. Проверьте адреса и откройте форму заново.",
        )
    } else {
        (
            "Неверная ссылка",
            "Укажите обычный полный адрес HTTP или HTTPS без внутренних адресов, учётных данных и запрещённых символов.",
        )
    };
    private_response(
        (
            code,
            pages::layout(
                title,
                explanation,
                &format!(
                    r#"<section class="section auth-section"><div class="container"><div class="auth-card">
                    <h1>{title}</h1><p>{explanation}</p>
                    <p><a href="/me/books/{book_id}/settings/sources">Открыть ссылки заново</a></p>
                    </div></div></section>"#
                ),
            ),
        ),
        &[],
    )
}

pub(super) async fn edit(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let book = match state
        .authoring
        .manageable_book_source_links(actor, book_id)
        .await
    {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(render(book_id, &book, &csrf), &cookies)
}

pub(super) async fn save(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<EditSourcesForm>,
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
    match state
        .authoring
        .update_book_source_links(
            actor,
            book_id,
            form.expected_revision,
            [&form.source_url, &form.extra_source_1, &form.extra_source_2],
        )
        .await
    {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{book_id}/settings#bp-origin")),
            &[],
        ),
        Err(AuthorError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Forbidden) => deny(StatusCode::FORBIDDEN),
        Err(AuthorError::Conflict) => problem(book_id, StatusCode::CONFLICT),
        Err(AuthorError::Invalid) => problem(book_id, StatusCode::BAD_REQUEST),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s019_source_editor_escapes_existing_urls_and_titles() {
        let book = ManagedBookSourceLinks {
            title: "<img src=x onerror=alert(1)>".to_owned(),
            primary: "https://example.org/a?x=\" onfocus=\"evil".to_owned(),
            extra: vec!["https://example.cn/?a=1&b=2".to_owned()],
            revision: 7,
        };
        let html = render(123, &book, "csrf").0;
        assert!(!html.contains("<img src=x"));
        assert!(!html.contains("onfocus=\"evil"));
        assert!(html.contains("&amp;b=2"));
        assert!(html.contains("name=\"expected_revision\" value=\"7\""));
    }
}
