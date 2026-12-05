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

fn chapter_numbers(text: &str) -> Result<Vec<i32>, AuthorError> {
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
        if !(1..MAX_BULK_SCHEDULE as i32).contains(&(last - first)) {
            return Err(AuthorError::Invalid);
        }
        return Ok((first..=last).collect());
    }
    let numbers = text
        .split(',')
        .take(MAX_BULK_SCHEDULE + 1)
        .map(number)
        .collect::<Result<Vec<_>, _>>()?;
    if !(2..=MAX_BULK_SCHEDULE).contains(&numbers.len()) {
        return Err(AuthorError::Invalid);
    }
    Ok(numbers)
}

pub(super) fn controls(book: i64, csrf: &str) -> String {
    let csrf = pages::escape_html(csrf);
    format!(
        r#"<section id="bulk-free-schedule"><h2>Отложить несколько глав</h2>
<p>Выберите от 2 до 100 бесплатных черновиков без расписания. Уже назначенные сроки не изменятся.</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<label for="bulk-free-numbers">Номера глав для отложки</label>
<input id="bulk-free-numbers" class="ui-input" name="bulk_numbers" maxlength="1200" required aria-describedby="bulk-free-numbers-help">
<p id="bulk-free-numbers-help">Список через запятую (2, 4, 7) или диапазон без пропущенных номеров (5-10).</p>
<label for="bulk-free-utc">Общая дата и время (UTC)</label>
<input id="bulk-free-utc" class="ui-input" name="bulk_utc" type="datetime-local" required>
<input type="hidden" name="action" value="bulk_schedule_preview">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Проверить массовую отложку</button>
</form></section>"#,
    )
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
<p>Главы: {chapters}.</p><p>Общий срок: {deadline} UTC.</p>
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
    if input.group_numbers.is_some()
        || input.group_plan.is_some()
        || input.before_no.is_some()
        || input.chapter_no.is_some()
        || input.chapter_id.is_some()
        || input.before_id.is_some()
        || input.revision.is_some()
        || input.current_key.is_some()
        || input.next_key.is_some()
    {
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
