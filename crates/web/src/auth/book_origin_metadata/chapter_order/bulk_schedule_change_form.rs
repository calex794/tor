//! BOOK-06: one owner preview and confirmation to move or cancel a group.
use super::preview_recovery::{conflict, retry_preview};
use super::{
    bulk_schedule_form::{chapter_numbers, format_deadline},
    deny, error, layout, pages, private_response, session_token_digest, AuthState, OrderForm,
};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use time::{macros::offset, UtcOffset};
use tor_books::{
    repositories::postgres::{BulkScheduleChange, BulkScheduleChangePreview, MAX_BULK_SCHEDULE},
    services::authoring::AuthorError,
};

pub(super) fn controls(book: i64, csrf: &str, selected: &str) -> String {
    let reschedule = reschedule(book, csrf, selected, "");
    let cancel = cancel(book, csrf, selected);
    format!(
        r#"<section id="bulk-schedule-change"><h2>Перенести или отменить отложку группы</h2>
<p>Выберите от 2 до 100 ожидающих глав. Введите номера через запятую или диапазон. Если выпуск хотя бы одной главы уже начат, ничего не изменится.</p>
{reschedule}
{cancel}</section>"#,
    )
}

pub(super) fn reschedule(book: i64, csrf: &str, selected: &str, utc: &str) -> String {
    let utc = pages::escape_html(utc);
    let csrf = pages::escape_html(csrf);
    format!(
        r#"<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<label for="bulk-move-numbers">Номера глав для переноса срока</label>
<input id="bulk-move-numbers" class="ui-input" value="{selected}" name="bulk_numbers" maxlength="1200" required>
<label for="bulk-move-utc">Новая общая дата и время (UTC)</label>
<input id="bulk-move-utc" class="ui-input" name="bulk_utc" type="datetime-local" value="{utc}" required>
<input type="hidden" name="action" value="bulk_move_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить перенос срока</button>
</form>"#,
    )
}

pub(super) fn cancel(book: i64, csrf: &str, selected: &str) -> String {
    let csrf = pages::escape_html(csrf);
    format!(
        r#"<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<label for="bulk-cancel-numbers">Номера глав для отмены отложки</label>
<input id="bulk-cancel-numbers" class="ui-input" value="{selected}" name="bulk_numbers" maxlength="1200" required>
<input type="hidden" name="action" value="bulk_cancel_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить отмену отложки</button>
</form>"#,
    )
}

fn deadline(epoch: i64) -> Option<String> {
    let utc = format_deadline(epoch, UtcOffset::UTC)?;
    let moscow = format_deadline(epoch, offset!(+3))?;
    Some(format!("{utc} UTC ({moscow} МСК)"))
}

fn render_preview(
    state: &AuthState,
    headers: &HeaderMap,
    preview: &BulkScheduleChangePreview,
) -> Response {
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let csrf_attr = pages::escape_html(&csrf);
    let payload = match serde_json::to_string(preview) {
        Ok(value) => pages::escape_html(&value),
        Err(_) => return error(AuthorError::Unavailable),
    };
    let description = match preview.change {
        BulkScheduleChange::Cancel => {
            "Сроки будут отменены. Главы останутся неопубликованными черновиками.".to_owned()
        }
        BulkScheduleChange::Move { deadline_epoch } => {
            let Some(new_deadline) = deadline(deadline_epoch) else {
                return error(AuthorError::Unavailable);
            };
            format!("Новый общий срок: {new_deadline}. Версии глав не меняются.")
        }
    };
    let mut list = String::new();
    for row in &preview.schedules {
        let Some(old_deadline) = deadline(row.scheduled_epoch) else {
            return error(AuthorError::Unavailable);
        };
        use std::fmt::Write as _;
        let _ = write!(list, "<li>Глава №{}: {old_deadline}</li>", row.chapter_no);
    }
    let book = preview.book_id;
    let action = match preview.change {
        BulkScheduleChange::Cancel => "Подтвердить отмену отложки группы",
        BulkScheduleChange::Move { .. } => "Подтвердить перенос срока группы",
    };
    let content = format!(
        r#"<h2>Предпросмотр изменения отложки</h2><p>{description}</p>
<p>Текущие сроки:</p><ul>{list}</ul>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<input type="hidden" name="action" value="bulk_schedule_change_apply">
<input type="hidden" name="csrf_token" value="{csrf_attr}">
<input type="hidden" name="bulk_plan" value="{payload}">
<button class="ui-button" type="submit">{action}</button>
<a href="/me/books/{book}/settings/chapter-order">Выбрать заново</a>
</form>"#,
    );
    private_response(layout(book, &csrf, &content), &cookies)
}

pub(super) const CONFLICT: &str = "Расписание группы не изменено. Проверьте, что у всех выбранных глав есть ожидающая отложка. Если срок или редакция изменились, проверьте главы и повторите предпросмотр.";

pub(super) async fn submit(
    state: &AuthState,
    headers: &HeaderMap,
    actor: i64,
    book: i64,
    input: OrderForm,
) -> Response {
    if input.mixes_bulk_with_order() {
        return error(AuthorError::Invalid);
    }
    if input.action != "bulk_schedule_change_apply" {
        if input.bulk_plan.is_some() {
            return error(AuthorError::Invalid);
        }
        let Some(raw) = input.bulk_numbers.as_deref() else {
            return error(AuthorError::Invalid);
        };
        let utc = match (input.action.as_str(), input.bulk_utc.as_deref()) {
            ("bulk_move_preview", Some(utc)) => Some(utc),
            ("bulk_cancel_preview", None) => None,
            _ => return error(AuthorError::Invalid),
        };
        let numbers = match chapter_numbers(raw) {
            Ok(numbers) => numbers,
            Err(err) => {
                return retry_preview(state, headers, actor, book, &input, err).await;
            }
        };
        return match state
            .authoring
            .preview_bulk_schedule_change(actor, book, &numbers, utc)
            .await
        {
            Ok(preview) => render_preview(state, headers, &preview),
            Err(err) => retry_preview(state, headers, actor, book, &input, err).await,
        };
    }

    if input.bulk_numbers.is_some() || input.bulk_utc.is_some() {
        return error(AuthorError::Invalid);
    }
    let Some(encoded) = input.bulk_plan.filter(|value| value.len() <= 32_768) else {
        return error(AuthorError::Invalid);
    };
    let Ok(preview) = serde_json::from_str::<BulkScheduleChangePreview>(&encoded) else {
        return error(AuthorError::Invalid);
    };
    if preview.book_id != book || preview.schedules.len() > MAX_BULK_SCHEDULE {
        return error(AuthorError::Invalid);
    }
    let Some(token) = state.cookies.session_token(headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let heading = match preview.change {
        BulkScheduleChange::Cancel => "Отложка отменена",
        BulkScheduleChange::Move { .. } => "Срок перенесён",
    };
    match state
        .authoring
        .apply_bulk_schedule_change(actor, &session_token_digest(&token), preview)
        .await
    {
        Ok(count) => {
            let (csrf, cookies) = state.cookies.csrf_for_page(headers);
            let content = format!(
                "<h2>{heading}</h2><p>Обновлено расписаний: {count}. Текст глав не опубликован.</p>"
            );
            private_response(layout(book, &csrf, &content), &cookies)
        }
        Err(AuthorError::Conflict) => conflict(state, headers, book, CONFLICT),
        Err(err) => error(err),
    }
}
