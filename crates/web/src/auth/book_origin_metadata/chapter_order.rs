//! Owner-only chapter actions with separate order, schedule and release confirmations.
use super::super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, Query, RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{Html, Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::collections::BTreeSet;
mod bulk_archive_form;
mod bulk_publish_form;
mod bulk_schedule_change_form;
mod bulk_schedule_form;
mod group_form;
mod opening_pause;
mod withdrawal_preview_form;
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::postgres::{ChapterDisplayMove, ChapterDisplayMovePreview},
    services::authoring::AuthorError,
};

#[derive(Deserialize)]
struct ArchivePage {
    archive_after: Option<i32>,
}

// A native GET form sends repeated fields. The values only prefill editable
// inputs; every operation still has its own authenticated preview and review.
fn checkbox_selection(raw: Option<&str>, key: &str) -> Result<String, AuthorError> {
    let Some(raw) = raw else {
        return Ok(String::new());
    };
    if raw.len() > 3200 {
        return Err(AuthorError::Invalid);
    }
    let mut numbers = BTreeSet::new();
    for field in raw.split('&') {
        let Some((name, value)) = field.split_once('=') else {
            continue;
        };
        if name != key {
            continue;
        }
        if value.is_empty() || value.len() > 10 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(AuthorError::Invalid);
        }
        let number = value.parse::<i32>().map_err(|_| AuthorError::Invalid)?;
        if number <= 0 || !numbers.insert(number) || numbers.len() > 100 {
            return Err(AuthorError::Invalid);
        }
    }
    Ok(numbers
        .into_iter()
        .map(|number| number.to_string())
        .collect::<Vec<_>>()
        .join(", "))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OrderForm {
    action: String,
    chapter_no: Option<i32>,
    before_no: Option<String>,
    chapter_id: Option<i64>,
    before_id: Option<i64>,
    revision: Option<i64>,
    current_key: Option<i64>,
    next_key: Option<i64>,
    group_numbers: Option<String>,
    group_plan: Option<String>,
    bulk_numbers: Option<String>,
    bulk_utc: Option<String>,
    bulk_plan: Option<String>,
    csrf_token: Option<String>,
}

impl OrderForm {
    fn mixes_bulk_with_order(&self) -> bool {
        self.group_numbers.is_some()
            || self.group_plan.is_some()
            || self.before_no.is_some()
            || self.chapter_no.is_some()
            || self.chapter_id.is_some()
            || self.before_id.is_some()
            || self.revision.is_some()
            || self.current_key.is_some()
            || self.next_key.is_some()
    }

    fn number_selection(&self) -> Result<(i32, Option<i32>), AuthorError> {
        if self.chapter_id.is_some()
            || self.before_id.is_some()
            || self.revision.is_some()
            || self.current_key.is_some()
            || self.next_key.is_some()
            || self.group_numbers.is_some()
            || self.group_plan.is_some()
        {
            return Err(AuthorError::Invalid);
        }
        let number = self.chapter_no.ok_or(AuthorError::Invalid)?;
        let before = self
            .before_no
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::parse::<i32>)
            .transpose()
            .map_err(|_| AuthorError::Invalid)?;
        Ok((number, before))
    }

    fn reviewed_move(&self, book: i64) -> Result<ChapterDisplayMovePreview, AuthorError> {
        if self.chapter_no.is_some()
            || self.before_no.is_some()
            || self.group_numbers.is_some()
            || self.group_plan.is_some()
        {
            return Err(AuthorError::Invalid);
        }
        Ok(ChapterDisplayMovePreview {
            book_id: book,
            revision: self.revision.ok_or(AuthorError::Invalid)?,
            selection: ChapterDisplayMove {
                chapter_id: self.chapter_id.ok_or(AuthorError::Invalid)?,
                before_chapter_id: self.before_id,
            },
            current_key: self.current_key.ok_or(AuthorError::Invalid)?,
            next_key: self.next_key.ok_or(AuthorError::Invalid)?,
        })
    }
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route(
        "/me/books/{id}/settings/chapter-order",
        get(page).post(submit),
    )
}

async fn page(
    State(state): State<AuthState>,
    Path(book): Path<i64>,
    Query(query): Query<ArchivePage>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    match state.authoring.owned_book(actor, book).await {
        Ok(Some(_)) => {
            let selected = match checkbox_selection(raw.as_deref(), "toc_chapter") {
                Ok(selected) => pages::escape_html(&selected),
                Err(err) => return error(err),
            };
            let restore_selected = match checkbox_selection(raw.as_deref(), "restore_chapter") {
                Ok(selected) => pages::escape_html(&selected),
                Err(err) => return error(err),
            };
            let archive_after = query.archive_after.unwrap_or(0);
            let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
            match state
                .authoring
                .owned_chapter_order_history(actor, book)
                .await
            {
                Ok(history) => {
                    let archived = state
                        .authoring
                        .list_archived_author_drafts(actor, book, archive_after)
                        .await;
                    match archived {
                        Ok(archived) => {
                            let pause = match opening_pause::panel(&state, &headers, book).await {
                                Ok(pause) => pause,
                                Err(err) => return error(err),
                            };
                            let panel = pause + &group_form::history_panel(&history)
                                + &bulk_archive_form::controls(
                                    book,
                                    &csrf,
                                    &archived,
                                    &selected,
                                    &restore_selected,
                                    archive_after,
                                );
                            private_response(form(book, &csrf, None, &panel, &selected), &cookies)
                        }
                        Err(err) => error(err),
                    }
                }
                Err(err) => error(err),
            }
        }
        Ok(None) => deny(StatusCode::NOT_FOUND),
        Err(err) => error(err),
    }
}

async fn submit(
    State(state): State<AuthState>,
    Path(book): Path<i64>,
    headers: HeaderMap,
    Form(input): Form<OrderForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, input.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    if matches!(
        input.action.as_str(),
        "bulk_schedule_preview" | "bulk_schedule_apply"
    ) {
        return bulk_schedule_form::submit(&state, &headers, actor, book, input).await;
    }
    if matches!(
        input.action.as_str(),
        "bulk_publish_preview" | "bulk_publish_apply"
    ) {
        return bulk_publish_form::submit(&state, &headers, actor, book, input).await;
    }
    if matches!(
        input.action.as_str(),
        "bulk_move_preview" | "bulk_cancel_preview" | "bulk_schedule_change_apply"
    ) {
        return bulk_schedule_change_form::submit(&state, &headers, actor, book, input).await;
    }
    if matches!(
        input.action.as_str(),
        "bulk_archive_preview" | "bulk_restore_preview" | "bulk_archive_apply"
    ) {
        return bulk_archive_form::submit(&state, &headers, actor, book, input).await;
    }
    if input.action == "published_withdrawal_preview" {
        return withdrawal_preview_form::submit(&state, &headers, actor, book, input).await;
    }
    if input.bulk_numbers.is_some() || input.bulk_utc.is_some() || input.bulk_plan.is_some() {
        return error(AuthorError::Invalid);
    }
    match input.action.as_str() {
        "preview" => {
            let (number, before) = match input.number_selection() {
                Ok(selection) => selection,
                Err(err) => return error(err),
            };
            match state
                .authoring
                .preview_owned_chapter_display_move_by_number(actor, book, number, before)
                .await
            {
                Ok(preview) => {
                    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
                    private_response(
                        form(book, &csrf, Some((preview, number, before)), "", ""),
                        &cookies,
                    )
                }
                Err(err) => error(err),
            }
        }
        "apply" => {
            let expected = match input.reviewed_move(book) {
                Ok(expected) => expected,
                Err(err) => return error(err),
            };
            let Some(token) = state.cookies.session_token(&headers) else {
                return deny(StatusCode::UNAUTHORIZED);
            };
            let digest = session_token_digest(&token);
            match state
                .authoring
                .apply_owned_chapter_display_move(actor, &digest, expected)
                .await
            {
                Ok(_) => private_response(Redirect::to(&format!("/books/{book}")), &[]),
                Err(AuthorError::Conflict) => {
                    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
                    let html = layout(
                        book,
                        &csrf,
                        r#"<p role="alert">Оглавление уже изменилось. Проверьте текущий порядок перед повтором.</p>"#,
                    );
                    private_response((StatusCode::CONFLICT, html), &cookies)
                }
                Err(err) => error(err),
            }
        }
        "group_preview" | "undo_preview" => {
            let (selection, before) = match group_form::selection(&input) {
                Ok(value) => value,
                Err(err) => return error(err),
            };
            match state
                .authoring
                .preview_owned_chapter_display_group_by_number(actor, book, selection, before)
                .await
            {
                Ok(preview) => {
                    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
                    private_response(group_form::review(book, &csrf, preview), &cookies)
                }
                Err(err) => error(err),
            }
        }
        "group_apply" | "undo_apply" => {
            let expected = match group_form::reviewed(book, &input) {
                Ok(value) => value,
                Err(err) => return error(err),
            };
            let Some(token) = state.cookies.session_token(&headers) else {
                return deny(StatusCode::UNAUTHORIZED);
            };
            let digest = session_token_digest(&token);
            match state
                .authoring
                .apply_owned_chapter_display_group(actor, &digest, expected)
                .await
            {
                Ok(_) => private_response(Redirect::to(&format!("/books/{book}")), &[]),
                Err(AuthorError::Conflict) => {
                    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
                    let html = layout(
                        book,
                        &csrf,
                        r#"<p role="alert">Оглавление уже изменилось или откат недоступен. Проверьте текущий порядок перед повтором.</p>"#,
                    );
                    private_response((StatusCode::CONFLICT, html), &cookies)
                }
                Err(err) => error(err),
            }
        }
        _ => deny(StatusCode::BAD_REQUEST),
    }
}

fn form(
    book: i64,
    csrf: &str,
    proposal: Option<(ChapterDisplayMovePreview, i32, Option<i32>)>,
    history: &str,
    selected: &str,
) -> Html<String> {
    let escaped_csrf = pages::escape_html(csrf);
    let html = if let Some((preview, number, before)) = proposal {
        let target = before.map_or_else(
            || "в конец оглавления".to_owned(),
            |no| format!("перед главой №{no}"),
        );
        let before_input = preview
            .selection
            .before_chapter_id
            .map_or_else(String::new, |id| {
                format!(r#"<input type="hidden" name="before_id" value="{id}">"#)
            });
        let result = if preview.current_key == preview.next_key {
            "Глава уже на этом месте."
        } else {
            "Изменится только место главы в оглавлении."
        };
        format!(
            r#"<p>Глава №{number}: {target}. {result}</p>
<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<input type="hidden" name="action" value="apply">
<input type="hidden" name="csrf_token" value="{escaped_csrf}">
<input type="hidden" name="chapter_id" value="{chapter}">
{before_input}
<input type="hidden" name="revision" value="{revision}">
<input type="hidden" name="current_key" value="{current_key}">
<input type="hidden" name="next_key" value="{next_key}">
<button class="ui-button" type="submit">Подтвердить перестановку</button>
<a href="/me/books/{book}/settings/chapter-order">Выбрать заново</a>
</form>"#,
            chapter = preview.selection.chapter_id,
            revision = preview.revision,
            current_key = preview.current_key,
            next_key = preview.next_key,
        )
    } else {
        format!(
            r#"<form class="author-editor__form" method="post" action="/me/books/{book}/settings/chapter-order">
<fieldset class="author-editor__panel"><legend>Переместить главу</legend>
<label for="chapter-number">Номер главы, которую нужно переместить</label>
<input id="chapter-number" class="ui-input" name="chapter_no" type="number" min="1" required>
<label for="before-number">Перед главой с номером</label>
<input id="before-number" class="ui-input" name="before_no" type="number" min="1" aria-describedby="before-empty">
<p id="before-empty">Оставьте поле пустым, чтобы переместить главу в конец оглавления.</p>
<input type="hidden" name="action" value="preview">
<input type="hidden" name="csrf_token" value="{escaped_csrf}">
<button class="ui-button" type="submit">Проверить перестановку</button>
</fieldset></form>"#,
        )
    };
    let html = if proposal.is_none() {
        let sections = r##"<nav aria-label="Разделы работы с главами">
<a href="#chapter-order">Порядок</a> ·
<a href="#bulk-free-publish">Публикация</a> ·
<a href="#bulk-free-schedule">Новая отложка</a> ·
<a href="#bulk-schedule-change">Перенос или отмена срока</a> ·
<a href="#bulk-draft-archive">Архив черновиков</a> ·
<a href="#published-withdrawal-preview">Проверка опубликованных глав</a>
</nav>"##;
        let group = group_form::controls(book, csrf, selected);
        format!(r#"{sections}<section id="chapter-order">{html}{group}</section>"#)
            + &bulk_publish_form::controls(book, csrf, selected)
            + &bulk_schedule_form::controls(book, csrf, selected)
            + &bulk_schedule_change_form::controls(book, csrf, selected)
            + &withdrawal_preview_form::controls(book, csrf, selected)
            + history
    } else {
        html
    };
    layout(book, csrf, &html)
}

fn layout(book: i64, csrf: &str, body: &str) -> Html<String> {
    let path = format!("/me/books/{book}/settings");
    let navigation = pages::account_navigation(&path, csrf);
    let html = format!(
        r#"<section class="me-page author-workspace author-editor"><div class="container account-layout">
{navigation}<div class="account-main"><h1>Действия с главами</h1>
<p>Номера глав, ссылки и права чтения не меняются. Перестановка ничего не публикует.</p>
{body}<p><a href="{path}/chapter-order">К действиям с главами</a> · <a href="{path}">Настройки книги</a></p>
</div></div></section>"#,
    );
    pages::private_account_layout(
        "Действия с главами",
        "Предварительный просмотр и подтверждение.",
        &html,
    )
}

fn error(err: AuthorError) -> Response {
    deny(match err {
        AuthorError::Invalid => StatusCode::BAD_REQUEST,
        AuthorError::Missing | AuthorError::Forbidden => StatusCode::NOT_FOUND,
        AuthorError::Conflict => StatusCode::CONFLICT,
        AuthorError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toc_selection_normalizes_native_checkboxes_and_rejects_bad_lists() {
        assert_eq!(checkbox_selection(None, "toc_chapter").unwrap(), "");
        assert_eq!(
            checkbox_selection(
                Some("toc_chapter=13&archive_after=9&restore_chapter=5&toc_chapter=3"),
                "toc_chapter",
            )
            .unwrap(),
            "3, 13"
        );
        assert_eq!(
            checkbox_selection(Some("toc_chapter=13&restore_chapter=5"), "restore_chapter")
                .unwrap(),
            "5"
        );
        for query in [
            "toc_chapter=0",
            "toc_chapter=2147483648",
            "toc_chapter=%22",
            "toc_chapter=1&toc_chapter=1",
        ] {
            assert_eq!(
                checkbox_selection(Some(query), "toc_chapter"),
                Err(AuthorError::Invalid)
            );
        }
        let query = (1..=101)
            .map(|number| format!("toc_chapter={number}"))
            .collect::<Vec<_>>()
            .join("&");
        assert_eq!(
            checkbox_selection(Some(&query), "toc_chapter"),
            Err(AuthorError::Invalid)
        );
    }
}
