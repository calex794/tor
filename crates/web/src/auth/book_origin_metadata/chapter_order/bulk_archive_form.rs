//! BOOK-07: owner-only reversible archive. No removal or publication routes.
use super::preview_recovery::{conflict, retry_preview};
use super::{
    bulk_schedule_form::chapter_numbers_with_min, deny, error, layout, pages, private_response,
    session_token_digest, AuthState, OrderForm,
};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::fmt::Write as _;
use tor_books::{
    repositories::postgres::{
        ArchivedAuthorDraft, BulkDraftArchiveAction, BulkDraftArchivePreview, MAX_BULK_SCHEDULE,
    },
    services::authoring::AuthorError,
};

pub(super) fn controls(
    book: i64,
    csrf: &str,
    archived: &[ArchivedAuthorDraft],
    selected: &str,
    restore_selected: &str,
    archive_after: i32,
) -> String {
    let mut list = String::new();
    if archived.is_empty() {
        list.push_str("<p>Нет черновиков на этой странице архива.</p>");
    } else {
        let _ = write!(
            list,
            r##"<form method="get" action="/me/books/{book}/settings/chapter-order#restore-numbers">
<input type="hidden" name="archive_after" value="{archive_after}">
<fieldset><legend>Черновики на этой странице</legend><ul>"##,
        );
        for row in archived.iter().take(MAX_BULK_SCHEDULE) {
            let _ = write!(
                list,
                r#"<li><label><input type="checkbox" name="restore_chapter" value="{number}"> Глава №{number}: {title}</label></li>"#,
                number = row.chapter_no,
                title = pages::escape_html(&row.title),
            );
        }
        list.push_str(
            r#"</ul><button class="ui-button ui-button--ghost" type="submit">Выбрать для восстановления</button></fieldset></form>"#,
        );
        if archived.len() > MAX_BULK_SCHEDULE {
            let next = archived[MAX_BULK_SCHEDULE - 1].chapter_no;
            let _ = write!(
                list,
                r#"<p><a href="/me/books/{book}/settings/chapter-order?archive_after={next}#bulk-draft-archive">Следующая страница архива</a></p>"#
            );
        }
    }
    let archive = archive(book, csrf, selected);
    let restore = restore(book, csrf, restore_selected);
    format!(
        r#"<section id="bulk-draft-archive"><h2>Архив черновиков</h2>
<p>Можно убрать из рабочих глав до 100 бесплатных черновиков, которые никогда не публиковались. Текст, номера и места в оглавлении сохранятся. Главы в архиве не занимают слоты автоотложки. Перед архивированием отмените действующую отложку.</p>
{archive}
{list}
{restore}</section>"#,
    )
}

pub(super) fn archive(book: i64, csrf: &str, selected: &str) -> String {
    let csrf = pages::escape_html(csrf);
    format!(
        r#"<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<label for="archive-numbers">Номера черновиков для архива</label>
<input id="archive-numbers" class="ui-input" value="{selected}" name="bulk_numbers" maxlength="1200" aria-describedby="archive-number-help" required>
<p id="archive-number-help">Один номер, список (2, 4, 7) или диапазон (5-10).</p>
<input type="hidden" name="action" value="bulk_archive_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить отправку в архив</button>
</form>"#,
    )
}

pub(super) fn restore(book: i64, csrf: &str, selected: &str) -> String {
    let csrf = pages::escape_html(csrf);
    format!(
        r#"<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<label for="restore-numbers">Номера черновиков для восстановления</label>
<input id="restore-numbers" class="ui-input" value="{selected}" name="bulk_numbers" maxlength="1200" aria-describedby="restore-number-help" required>
<p id="restore-number-help">Укажите до 100 номеров из архива через запятую или диапазоном.</p>
<input type="hidden" name="action" value="bulk_restore_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить восстановление</button>
</form>"#,
    )
}

fn render_preview(
    state: &AuthState,
    headers: &HeaderMap,
    preview: &BulkDraftArchivePreview,
) -> Response {
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let csrf_attr = pages::escape_html(&csrf);
    let payload = match serde_json::to_string(preview) {
        Ok(value) => pages::escape_html(&value),
        Err(_) => return error(AuthorError::Unavailable),
    };
    let mut numbers: Vec<_> = preview.chapters.iter().map(|row| row.chapter_no).collect();
    numbers.sort_unstable();
    let chapters = numbers
        .iter()
        .map(i32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let action = match preview.action {
        BulkDraftArchiveAction::Archive => "Подтвердить отправку в архив",
        BulkDraftArchiveAction::Restore => "Подтвердить восстановление черновиков",
    };
    let book = preview.book_id;
    let content = format!(
        r#"<h2>Предпросмотр изменения архива</h2>
<p>Главы: {chapters}.</p>
<p>Текст и номера сохранятся. Читателям ничего не откроется.</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<input type="hidden" name="action" value="bulk_archive_apply">
<input type="hidden" name="csrf_token" value="{csrf_attr}">
<input type="hidden" name="bulk_plan" value="{payload}">
<button class="ui-button" type="submit">{action}</button>
<a href="/me/books/{book}/settings/chapter-order">Выбрать заново</a>
</form>"#,
    );
    private_response(layout(book, &csrf, &content), &cookies)
}

pub(super) const CONFLICT: &str = "Архив не изменён. Проверьте, что выбраны бесплатные черновики без действующей отложки, или главы из архива для восстановления. Затем повторите предпросмотр.";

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
    if input.action != "bulk_archive_apply" {
        if input.bulk_plan.is_some() {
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
        let action = match input.action.as_str() {
            "bulk_archive_preview" => BulkDraftArchiveAction::Archive,
            "bulk_restore_preview" => BulkDraftArchiveAction::Restore,
            _ => return error(AuthorError::Invalid),
        };
        return match state
            .authoring
            .preview_bulk_draft_archive(actor, book, &numbers, action)
            .await
        {
            Ok(preview) => render_preview(state, headers, &preview),
            Err(err) => retry_preview(state, headers, actor, book, &input, err).await,
        };
    }

    if input.bulk_numbers.is_some() {
        return error(AuthorError::Invalid);
    }
    let Some(encoded) = input.bulk_plan.filter(|value| value.len() <= 32_768) else {
        return error(AuthorError::Invalid);
    };
    let Ok(preview) = serde_json::from_str::<BulkDraftArchivePreview>(&encoded) else {
        return error(AuthorError::Invalid);
    };
    if preview.book_id != book || preview.chapters.len() > MAX_BULK_SCHEDULE {
        return error(AuthorError::Invalid);
    }
    let Some(token) = state.cookies.session_token(headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let heading = match preview.action {
        BulkDraftArchiveAction::Archive => "Черновики в архиве",
        BulkDraftArchiveAction::Restore => "Черновики восстановлены",
    };
    match state
        .authoring
        .apply_bulk_draft_archive(actor, &session_token_digest(&token), preview)
        .await
    {
        Ok(count) => {
            let (csrf, cookies) = state.cookies.csrf_for_page(headers);
            let content = format!(
                r#"<h2>{heading}</h2><p>Обновлено глав: {count}. Текст глав не опубликован.</p><p><a href="/me/books/{book}/settings/chapter-order?archive_after=0#bulk-draft-archive">Открыть архив черновиков</a></p>"#
            );
            private_response(layout(book, &csrf, &content), &cookies)
        }
        Err(AuthorError::Conflict) => conflict(state, headers, book, CONFLICT),
        Err(err) => error(err),
    }
}
