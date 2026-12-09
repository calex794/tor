//! BOOK-06: explicit preview/confirm for scheduling unscheduled FREE drafts.
use super::{
    deny, error, layout, pages, private_response, session_token_digest, AuthState, OrderForm,
};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use tor_books::{
    repositories::postgres::{BulkFreeSchedulePreview, MAX_BULK_SCHEDULE},
    services::authoring::AuthorError,
};

pub(super) fn chapter_numbers(text: &str) -> Result<Vec<i32>, AuthorError> {
    chapter_numbers_with_min(text, 2)
}

pub(super) fn chapter_numbers_with_min(
    text: &str,
    minimum: usize,
) -> Result<Vec<i32>, AuthorError> {
    if text.len() > 1200 {
        return Err(AuthorError::Invalid);
    }
    let number = |part: &str| {
        part.trim()
            .parse::<i32>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or(AuthorError::Invalid)
    };
    if let Some((first, last)) = text.split_once('-') {
        let first = number(first)?;
        let last = number(last)?;
        let span = usize::try_from(last - first).map_err(|_| AuthorError::Invalid)?;
        if !(1..MAX_BULK_SCHEDULE).contains(&span) {
            return Err(AuthorError::Invalid);
        }
        return Ok((first..=last).collect());
    }
    let numbers = text
        .split(',')
        .take(MAX_BULK_SCHEDULE + 1)
        .map(number)
        .collect::<Result<Vec<_>, _>>()?;
    if !(minimum..=MAX_BULK_SCHEDULE).contains(&numbers.len()) {
        return Err(AuthorError::Invalid);
    }
    Ok(numbers)
}

pub(super) fn controls(book: i64, csrf: &str, selected: &str) -> String {
    let csrf = pages::escape_html(csrf);
    format!(
        r#"<section id="bulk-free-schedule"><h2>Отложить несколько глав</h2>
<p>Выберите от 2 до 100 бесплатных черновиков без расписания. Уже назначенные сроки не изменятся.</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<label for="bulk-free-numbers">Номера глав для отложки</label>
<input id="bulk-free-numbers" class="ui-input" value="{selected}" name="bulk_numbers" maxlength="1200" required aria-describedby="bulk-free-numbers-help">
<p id="bulk-free-numbers-help">Список через запятую (2, 4, 7) или диапазон без пропущенных номеров (5-10).</p>
<label for="bulk-free-utc">Общая дата и время (UTC)</label>
<input id="bulk-free-utc" class="ui-input" name="bulk_utc" type="datetime-local" required>
<input type="hidden" name="action" value="bulk_schedule_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить массовую отложку</button>
</form></section>"#,
    )
}

pub(super) fn format_deadline(epoch: i64, offset: time::UtcOffset) -> Option<String> {
    use time::{macros::format_description, OffsetDateTime};
    OffsetDateTime::from_unix_timestamp(epoch)
        .ok()?
        .to_offset(offset)
        .format(format_description!("[year]-[month]-[day] [hour]:[minute]"))
        .ok()
}

fn moscow_deadline(epoch: i64) -> Option<String> {
    format_deadline(epoch, time::macros::offset!(+3))
}

fn render_preview(
    state: &AuthState,
    headers: &HeaderMap,
    preview: &BulkFreeSchedulePreview,
    utc: &str,
) -> Response {
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let csrf_attr = pages::escape_html(&csrf);
    let deadline = pages::escape_html(utc).replace('T', " ");
    let Some(moscow) = moscow_deadline(preview.deadline_epoch) else {
        return error(AuthorError::Unavailable);
    };
    let payload = match serde_json::to_string(preview) {
        Ok(value) => pages::escape_html(&value),
        Err(_) => return error(AuthorError::Unavailable),
    };
    let book = preview.book_id;
    let chapters = preview
        .chapters
        .iter()
        .map(|chapter| chapter.chapter_no.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let content = format!(
        r#"<h2>Предпросмотр массовой отложки</h2>
<p>Главы: {chapters}.</p><p>Общий срок: {deadline} UTC ({moscow} МСК).</p>
<p>Сейчас главы не публикуются. В назначенное время каждая глава проверяется отдельно.
Если её текст изменился после назначения срока, она останется черновиком.</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<input type="hidden" name="action" value="bulk_schedule_apply">
<input type="hidden" name="csrf_token" value="{csrf_attr}">
<input type="hidden" name="bulk_plan" value="{payload}">
<button class="ui-button" type="submit">Подтвердить массовую отложку</button>
</form>"#,
    );
    private_response(layout(book, &csrf, &content), &cookies)
}

fn conflict(state: &AuthState, headers: &HeaderMap, book: i64) -> Response {
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let content = r#"<p role="alert">Отложка не назначена. Проверьте, что книга одобрена, а все выбранные главы остаются бесплатными черновиками без расписания, и повторите предпросмотр.</p>"#;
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
    if input.mixes_bulk_with_order() {
        return error(AuthorError::Invalid);
    }
    if input.action == "bulk_schedule_preview" {
        if input.bulk_plan.is_some() {
            return error(AuthorError::Invalid);
        }
        let (Some(raw), Some(utc)) = (input.bulk_numbers.as_deref(), input.bulk_utc.as_deref())
        else {
            return error(AuthorError::Invalid);
        };
        let numbers = match chapter_numbers(raw) {
            Ok(numbers) => numbers,
            Err(err) => return error(err),
        };
        return match state
            .authoring
            .preview_bulk_free_schedule_by_number(actor, book, &numbers, utc)
            .await
        {
            Ok(preview) => render_preview(state, headers, &preview, utc),
            Err(AuthorError::Conflict) => conflict(state, headers, book),
            Err(err) => error(err),
        };
    }

    if input.bulk_numbers.is_some() || input.bulk_utc.is_some() {
        return error(AuthorError::Invalid);
    }
    let Some(encoded) = input.bulk_plan.filter(|value| value.len() <= 32_768) else {
        return error(AuthorError::Invalid);
    };
    let Ok(preview) = serde_json::from_str::<BulkFreeSchedulePreview>(&encoded) else {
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
        .apply_bulk_free_schedule(actor, &session_token_digest(&token), preview)
        .await
    {
        Ok(count) => {
            let (csrf, cookies) = state.cookies.csrf_for_page(headers);
            let content = format!(
                "<h2>Отложка назначена</h2><p>В расписание добавлено глав: {count}. Текст пока не опубликован.</p>"
            );
            private_response(layout(book, &csrf, &content), &cookies)
        }
        Err(AuthorError::Conflict) => conflict(state, headers, book),
        Err(err) => error(err),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn range_selection_respects_the_limit_near_i32_max() {
        let max = i32::MAX;
        let span = i32::try_from(super::MAX_BULK_SCHEDULE - 1).unwrap();
        let first = max - span;
        let chapters = super::chapter_numbers(&format!("{first}-{max}")).unwrap();
        assert_eq!(chapters.len(), super::MAX_BULK_SCHEDULE);
        assert_eq!(chapters.first(), Some(&first));
        assert_eq!(chapters.last(), Some(&max));
        assert!(super::chapter_numbers(&format!("{}-{max}", first - 1)).is_err());
        assert!(super::chapter_numbers(&format!("{max}-{first}")).is_err());
        assert!(super::chapter_numbers(&format!("{max}-{max}")).is_err());
    }

    #[test]
    fn preview_shows_moscow_next_calendar_day() {
        let utc = time::macros::datetime!(2027-01-01 21:30 UTC);
        assert_eq!(
            super::moscow_deadline(utc.unix_timestamp()).as_deref(),
            Some("2027-01-02 00:30")
        );
    }
}
