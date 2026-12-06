//! BOOK-06: preview exact editions, then explicitly release FREE drafts.
use super::{
    bulk_schedule_form::chapter_numbers, deny, error, layout, pages, private_response,
    session_token_digest, AuthState, OrderForm,
};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use tor_books::{
    repositories::postgres::{BulkFreePublishPreview, MAX_BULK_SCHEDULE},
    services::authoring::AuthorError,
};

pub(super) fn controls(book: i64, csrf: &str, selected: &str) -> String {
    let csrf = pages::escape_html(csrf);
    format!(
        r#"<section id="bulk-free-publish"><h2>Опубликовать несколько глав</h2>
<p>Выберите от 2 до 100 бесплатных черновиков без расписания. После подтверждения вся группа станет доступна читателям в рамках настроек книги.</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<label for="bulk-publish-numbers">Номера глав для публикации</label>
<input id="bulk-publish-numbers" class="ui-input" value="{selected}" name="bulk_numbers" maxlength="1200" required aria-describedby="bulk-publish-numbers-help">
<p id="bulk-publish-numbers-help">Список через запятую (2, 4, 7) или диапазон без пропущенных номеров (5-10).</p>
<input type="hidden" name="action" value="bulk_publish_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить публикацию группы</button>
</form></section>"#,
    )
}

fn render_preview(
    state: &AuthState,
    headers: &HeaderMap,
    preview: &BulkFreePublishPreview,
) -> Response {
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let csrf_attr = pages::escape_html(&csrf);
    let payload = match serde_json::to_string(preview) {
        Ok(value) => pages::escape_html(&value),
        Err(_) => return error(AuthorError::Unavailable),
    };
    let book = preview.book_id;
    let mut numbers: Vec<_> = preview.chapters.iter().map(|row| row.chapter_no).collect();
    numbers.sort_unstable();
    let chapters = numbers
        .iter()
        .map(i32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let content = format!(
        r#"<h2>Предпросмотр публикации группы</h2>
<p>Главы: {chapters}.</p>
<p>После подтверждения эти редакции будут опубликованы сразу. Если хотя бы одна глава изменилась, не будет опубликована ни одна.</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<input type="hidden" name="action" value="bulk_publish_apply">
<input type="hidden" name="csrf_token" value="{csrf_attr}">
<input type="hidden" name="bulk_plan" value="{payload}">
<button class="ui-button" type="submit">Опубликовать выбранные главы сейчас</button>
<a href="/me/books/{book}/settings/chapter-order">Выбрать заново</a>
</form>"#,
    );
    private_response(layout(book, &csrf, &content), &cookies)
}

fn conflict(state: &AuthState, headers: &HeaderMap, book: i64) -> Response {
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let content = r#"<p role="alert">Группа не опубликована. Проверьте, что книга одобрена, а все выбранные главы остаются бесплатными черновиками без расписания, и повторите предпросмотр.</p>"#;
    private_response(
        (StatusCode::CONFLICT, layout(book, &csrf, content)),
        &cookies,
    )
}

pub(super) async fn submit(
    state: &AuthState,
    headers: &HeaderMap,
    actor: i64,
    book: i64,
    input: OrderForm,
) -> Response {
    if input.mixes_bulk_with_order() || input.bulk_utc.is_some() {
        return error(AuthorError::Invalid);
    }
    if input.action == "bulk_publish_preview" {
        if input.bulk_plan.is_some() {
            return error(AuthorError::Invalid);
        }
        let Some(raw) = input.bulk_numbers.as_deref() else {
            return error(AuthorError::Invalid);
        };
        let numbers = match chapter_numbers(raw) {
            Ok(numbers) => numbers,
            Err(err) => return error(err),
        };
        return match state
            .authoring
            .preview_bulk_free_publish(actor, book, &numbers)
            .await
        {
            Ok(preview) => render_preview(state, headers, &preview),
            Err(AuthorError::Conflict) => conflict(state, headers, book),
            Err(err) => error(err),
        };
    }

    if input.bulk_numbers.is_some() {
        return error(AuthorError::Invalid);
    }
    let Some(encoded) = input.bulk_plan.filter(|value| value.len() <= 32_768) else {
        return error(AuthorError::Invalid);
    };
    let Ok(preview) = serde_json::from_str::<BulkFreePublishPreview>(&encoded) else {
        return error(AuthorError::Invalid);
    };
    if preview.book_id != book || preview.chapters.len() > MAX_BULK_SCHEDULE {
        return error(AuthorError::Invalid);
    }
    let Some(token) = state.cookies.session_token(headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    match state
        .authoring
        .apply_bulk_free_publish(actor, &session_token_digest(&token), preview)
        .await
    {
        Ok(count) => {
            let (csrf, cookies) = state.cookies.csrf_for_page(headers);
            let content = format!(
                r#"<h2>Главы опубликованы</h2><p>Опубликовано глав: {count}.</p><p><a href="/books/{book}#chapters">Открыть оглавление</a></p>"#
            );
            private_response(layout(book, &csrf, &content), &cookies)
        }
        Err(AuthorError::Conflict) => conflict(state, headers, book),
        Err(err) => error(err),
    }
}
