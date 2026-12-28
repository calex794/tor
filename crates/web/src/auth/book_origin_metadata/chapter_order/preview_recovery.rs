//! A failed preview can only return to the same preview. Never echo a commit plan.
use super::{
    bulk_archive_form, bulk_publish_form, bulk_schedule_change_form, bulk_schedule_form, error,
    layout, pages, private_response, withdrawal_preview_form, AuthState, OrderForm,
};
use axum::{
    http::{HeaderMap, StatusCode},
    response::Response,
};
use tor_books::services::authoring::AuthorError;

pub(super) fn conflict(
    state: &AuthState,
    headers: &HeaderMap,
    book: i64,
    reason: &str,
) -> Response {
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let content = format!(r#"<p role="alert">{reason}</p>"#);
    private_response(
        (StatusCode::CONFLICT, layout(book, &csrf, &content)),
        &cookies,
    )
}

pub(super) async fn retry_preview(
    state: &AuthState,
    headers: &HeaderMap,
    actor: i64,
    book: i64,
    input: &OrderForm,
    err: AuthorError,
) -> Response {
    let status = match err {
        AuthorError::Invalid => StatusCode::BAD_REQUEST,
        AuthorError::Conflict => StatusCode::CONFLICT,
        _ => return error(err),
    };
    // Number parsing can fail before the repository has checked ownership.
    let raw = input.bulk_numbers.as_deref().unwrap_or_default();
    let utc = input.bulk_utc.as_deref().unwrap_or_default();
    if raw.len() > 1200 || utc.len() > 32 {
        return error(err);
    }
    match state.authoring.owned_book(actor, book).await {
        Ok(Some(_)) => {}
        Ok(None) => return error(AuthorError::Missing),
        Err(failure) => return error(failure),
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let numbers = pages::escape_html(raw);
    let (reason, form) = match input.action.as_str() {
        "bulk_schedule_preview" => (
            bulk_schedule_form::CONFLICT,
            bulk_schedule_form::controls(book, &csrf, &numbers, utc),
        ),
        "bulk_publish_preview" => (
            bulk_publish_form::CONFLICT,
            bulk_publish_form::controls(book, &csrf, &numbers),
        ),
        "bulk_move_preview" => (
            bulk_schedule_change_form::CONFLICT,
            bulk_schedule_change_form::reschedule(book, &csrf, &numbers, utc),
        ),
        "bulk_cancel_preview" => (
            bulk_schedule_change_form::CONFLICT,
            bulk_schedule_change_form::cancel(book, &csrf, &numbers),
        ),
        "bulk_archive_preview" => (
            bulk_archive_form::CONFLICT,
            bulk_archive_form::archive(book, &csrf, &numbers),
        ),
        "bulk_restore_preview" => (
            bulk_archive_form::CONFLICT,
            bulk_archive_form::restore(book, &csrf, &numbers),
        ),
        "published_withdrawal_preview" => (
            "Проверьте, что книга и все выбранные главы опубликованы. Уберите из списка черновики и главы с отложенным выпуском.",
            withdrawal_preview_form::controls(book, &csrf, &numbers),
        ),
        _ => return error(err),
    };
    let message = if err == AuthorError::Invalid {
        if input.bulk_utc.is_some() {
            "Проверьте срок выпуска и номера глав. Укажите будущую дату по UTC и от 2 до 100 разных номеров через запятую или диапазоном."
        } else if matches!(
            input.action.as_str(),
            "bulk_publish_preview" | "bulk_cancel_preview"
        ) {
            "Укажите от 2 до 100 разных номеров глав через запятую или диапазоном, например 5-10."
        } else {
            "Укажите от 1 до 100 разных номеров глав через запятую или диапазоном, например 5-10."
        }
    } else {
        reason
    };
    let content = format!(
        r#"<p role="alert">{message}</p>{form}<p><a href="/books/{book}#chapters">Вернуться к оглавлению</a></p>"#
    );
    private_response((status, layout(book, &csrf, &content)), &cookies)
}
