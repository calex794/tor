//! Preview only. No submit-to-withdraw action or change to reader rights.
use super::preview_recovery::retry_preview;
use super::{
    bulk_schedule_form::chapter_numbers_with_min, deny, error, layout, pages, private_response,
    session_token_digest, AuthState, OrderForm,
};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::fmt::Write as _;
use tor_books::services::authoring::AuthorError;

pub(super) fn controls(book: i64, csrf: &str, selected: &str) -> String {
    let csrf = pages::escape_html(csrf);
    format!(
        r#"<section id="published-withdrawal-preview"><h2>Проверка опубликованных глав</h2>
<p>Показывает, есть ли у выбранных глав покупки и сохранённые редакции. Эта проверка ничего не снимает с публикации.</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<label for="withdrawal-numbers">Номера опубликованных глав</label>
<input id="withdrawal-numbers" class="ui-input" value="{selected}" name="bulk_numbers" maxlength="1200" aria-describedby="withdrawal-number-help" required>
<p id="withdrawal-number-help">Один номер, список (2, 4, 7) или диапазон (5-10), до 100 глав.</p>
<input type="hidden" name="action" value="published_withdrawal_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить опубликованные главы</button>
</form></section>"#,
    )
}

pub(super) async fn submit(
    state: &AuthState,
    headers: &HeaderMap,
    actor: i64,
    book: i64,
    input: OrderForm,
) -> Response {
    if input.mixes_bulk_with_order() || input.bulk_utc.is_some() || input.bulk_plan.is_some() {
        return error(AuthorError::Invalid);
    }
    let Some(raw) = input.bulk_numbers.as_deref() else {
        return error(AuthorError::Invalid);
    };
    let numbers = match chapter_numbers_with_min(raw, 1) {
        Ok(numbers) => numbers,
        Err(err) => {
            return retry_preview(state, headers, actor, book, &input, err).await;
        }
    };
    let Some(token) = state.cookies.session_token(headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let preview = match state
        .authoring
        .preview_published_chapter_withdrawal(actor, &session_token_digest(&token), book, &numbers)
        .await
    {
        Ok(preview) => preview,
        Err(err) => {
            return retry_preview(state, headers, actor, book, &input, err).await;
        }
    };
    let mut list = String::new();
    for row in preview.chapters {
        let facts: Vec<&str> = [
            (row.has_purchase_history, "есть история покупок"),
            (
                row.has_saved_free_pin,
                "есть сохранённая бесплатная редакция",
            ),
            (
                row.has_layer_free_archive,
                "есть бесплатная редакция в архиве слоя",
            ),
            (row.has_working_draft, "есть рабочий черновик"),
        ]
        .into_iter()
        .filter_map(|(present, label)| present.then_some(label))
        .collect();
        let summary = if facts.is_empty() {
            "в этой проверке связанных записей не найдено".to_owned()
        } else {
            facts.join(", ")
        };
        write!(list, "<li>Глава №{}: {summary}.</li>", row.chapter_no).expect("write String");
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let html = format!(
        r#"<h2>Проверка опубликованных глав</h2>
<p>Публикация и права чтения не изменились.</p>
<ul>{list}</ul>
<p>Здесь нельзя снять главу с публикации.</p>"#,
    );
    private_response(layout(book, &csrf, &html), &cookies)
}
