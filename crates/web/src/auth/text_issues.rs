//! E-12 browser workflow. Only authenticated users may submit text corrections.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write as _;
use tor_accounts::services::security::session_token_digest;
use tor_discussions::repositories::text_issues::{
    CreatedIssue, IssueError, NewTextIssue, PgTextIssues, StatusMutation,
};

#[derive(Deserialize)]
pub(super) struct IssueForm {
    csrf_token: Option<String>,
    version_id: i64,
    block_index: i32,
    selection_start: i32,
    selection_end: i32,
    quote: String,
    suggested_text: String,
    issue_type: String,
    return_to_public: Option<String>,
}

#[derive(Default, Deserialize)]
pub(super) struct IssuesQuery {
    status: Option<String>,
    after: Option<i64>,
    error: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct StatusForm {
    csrf_token: Option<String>,
    status: String,
    resolution_note: Option<String>,
}

fn status(error: IssueError) -> StatusCode {
    match error {
        IssueError::Invalid => StatusCode::BAD_REQUEST,
        IssueError::NotVisible => StatusCode::NOT_FOUND,
        IssueError::Conflict => StatusCode::CONFLICT,
        IssueError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

fn issue_destination(chapter_id: i64, result: &str, from_public: Option<&str>) -> String {
    // Only the literal 1 selects our internal public reader. No redirect URLs.
    if from_public == Some("1") {
        format!("/reader/{chapter_id}?issue={result}#text-issues")
    } else {
        format!("/read/{chapter_id}?issue={result}")
    }
}

pub(super) async fn submit(
    State(state): State<AuthState>,
    Path(chapter_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<IssueForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !form
            .csrf_token
            .as_deref()
            .is_some_and(|csrf| state.cookies.valid_csrf(&headers, csrf))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(code) => return deny(code),
    };
    // Shared PG limiter rather than one in-memory counter per web instance.
    let key = session_token_digest(&format!("action:text_issue:user:{actor}"));
    let permitted = match state.accounts.permit_auth_attempt(&key, 20, 60).await {
        Ok(permitted) => permitted,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !permitted {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    }
    let source = if let Some(loader) = state.free_content.as_ref() {
        let digest = state
            .cookies
            .session_token(&headers)
            .map(|token| session_token_digest(&token));
        match loader
            .source_for_session(chapter_id, form.version_id, digest.as_ref())
            .await
        {
            Ok(Some(source)) => Some(source),
            Ok(None) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        None
    };
    let repo = PgTextIssues::new(state.accounts.pool().clone());
    let created = repo
        .create_free_with_source(
            actor,
            NewTextIssue {
                chapter_id,
                version_id: form.version_id,
                block_index: form.block_index,
                selection_start: form.selection_start,
                selection_end: form.selection_end,
                quote: &form.quote,
                suggestion: &form.suggested_text,
                issue_type: &form.issue_type,
            },
            source.as_deref(),
        )
        .await;
    match created {
        Ok(CreatedIssue::Added(_)) => private_response(
            Redirect::to(&issue_destination(
                chapter_id,
                "sent",
                form.return_to_public.as_deref(),
            )),
            &[],
        ),
        Ok(CreatedIssue::Replayed(_)) => private_response(
            Redirect::to(&issue_destination(
                chapter_id,
                "repeat",
                form.return_to_public.as_deref(),
            )),
            &[],
        ),
        Err(err) => deny(status(err)),
    }
}

fn issue_status_options(current: &str) -> String {
    let mut options = String::new();
    for (value, label) in [
        ("new", "Новая"),
        ("in_review", "В работе"),
        ("fixed", "Исправлена"),
        ("rejected", "Отклонена"),
    ] {
        let selected = if value == current { " selected" } else { "" };
        write!(
            options,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )
        .expect("writing to String");
    }
    options
}

pub(super) async fn author_page(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    Query(query): Query<IssuesQuery>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(code) => return deny(code),
    };
    let repo = PgTextIssues::new(state.accounts.pool().clone());
    let page = match repo
        .author_page(actor, book_id, query.status.as_deref(), query.after)
        .await
    {
        Ok(Some(page)) => page,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(err) => return deny(status(err)),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let can_edit_chapter = page.can_edit_chapter;
    let book_link = if can_edit_chapter {
        format!("<a href=\"/me/books/{book_id}\">К книге</a>")
    } else {
        format!("<a href=\"/books/{book_id}\">К книге</a>")
    };
    let mut cards = String::new();
    for issue in page.issues {
        let name = match issue.issue_type.as_str() {
            "typo" => "Опечатка",
            "formatting" => "Оформление",
            "broken_link" => "Нерабочая ссылка",
            "factual" => "Фактическая ошибка",
            "continuity" => "Несогласованность сюжета",
            "other" => "Другое",
            _ => "Неизвестный тип",
        };
        let status_name = match issue.status.as_str() {
            "new" => "Новая",
            "in_review" => "В работе",
            "fixed" => "Исправлена",
            "rejected" => "Отклонена",
            _ => "Неизвестное состояние",
        };
        let status_options = issue_status_options(&issue.status);
        let quote = pages::escape_html(&issue.quote);
        let suggestion = pages::escape_html(&issue.suggested_text);
        let old_note = issue.resolution_note.as_deref().unwrap_or("");
        let resolution = issue.resolved_version_id.map_or_else(String::new, |id| {
            format!("<p>Исправлено в опубликованной редакции №{id}</p>")
        });
        let edit_action = if issue.is_paid {
            format!(
                "<p>Обращение к купленной редакции. Изменить её может только владелец; \
                 <a href=\"/me/books/{book_id}\">управление книгой</a>.</p>"
            )
        } else if can_edit_chapter {
            format!(
                "<p><a href=\"/me/books/{book_id}/chapters/{}/edit\">Открыть редактор</a></p>",
                issue.chapter_id
            )
        } else {
            "<p>Изменять текст главы может только владелец книги. Передайте ему обращение.</p>"
                .to_owned()
        };
        write!(
            cards,
            r#"<article class="admin-record" data-testid="author-text-issue"><h2>{name}</h2>
            <div class="admin-record__meta"><p>Состояние: {status_name}</p>
            <p>Глава №{chapter}, версия №{version}, фрагмент №{block}</p></div>
            <blockquote aria-label="Фрагмент главы">{quote}</blockquote>
            <p><strong>Предложение:</strong> {suggestion}</p>{resolution}
            {edit_action}
            <form method="post" action="/me/books/{book_id}/issues/{id}/status" class="admin-form">
            <input type="hidden" name="csrf_token" value="{csrf}">
            <label>Состояние
              <select class="ui-select" name="status">{status_options}</select>
            </label>
            <label>Комментарий к решению
              <textarea class="ui-textarea" name="resolution_note" maxlength="1000">{old_note}</textarea>
            </label>
            <button class="ui-button" type="submit">Сохранить состояние</button></form></article>"#,
            chapter=issue.chapter_id,
            version=issue.version_id,
            block=issue.block_index,
            id=issue.id,
            csrf=pages::escape_html(&csrf),
            old_note=pages::escape_html(old_note)
        )
        .expect("String");
    }
    if cards.is_empty() {
        cards.push_str(r#"<p class="admin-report-empty">Обращений по выбранному фильтру нет.</p>"#);
    }
    let current_filter = query.status.as_deref().unwrap_or("");
    let mut filters = String::new();
    for (value, label) in [
        ("", "Все"),
        ("new", "Новые"),
        ("in_review", "В работе"),
        ("fixed", "Исправленные"),
        ("rejected", "Отклонённые"),
    ] {
        let query_prefix = if value.is_empty() { "" } else { "?status=" };
        let current = if value == current_filter {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(
            filters,
            r#"<a href="/me/books/{book_id}/issues{query_prefix}{value}"{current}>{label}</a>"#
        )
        .expect("writing to String");
    }
    let navigation = if let Some(after) = page.next {
        let filter = query.status.as_deref().map_or(String::new(), |v| {
            format!("&amp;status={}", pages::escape_html(v))
        });
        format!("<p><a href=\"/me/books/{book_id}/issues?after={after}{filter}\">Следующая страница</a></p>")
    } else {
        String::new()
    };
    let revision_warning = if query.error.as_deref() == Some("revision") {
        "<p role=\"alert\">Сначала опубликуйте исправленную редакцию главы. До этого обращение нельзя закрыть как исправленное.</p>"
    } else {
        ""
    };
    let body = format!(
        r#"<div class="text-issues-workspace">
        <header class="ui-page-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title">Ошибки текста</h1>
        <p class="ui-page-header__text">{title}</p></div><p>{book_link}</p></header>
        {revision_warning}
        <nav class="moderation-queues" aria-label="Состояние обращений">{filters}</nav>
        {cards}{navigation}</div>"#,
        title = pages::escape_html(&page.book_title)
    );
    private_response(
        pages::private_account_layout(
            "Ошибки текста",
            "Очередь исправлений автора.",
            &pages::account_workspace(
                &format!("/me/books/{book_id}/issues"),
                &csrf,
                "author-workspace author-editor",
                &body,
            ),
        ),
        &cookies,
    )
}

pub(super) async fn change_status(
    State(state): State<AuthState>,
    Path((book_id, issue_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Form(form): Form<StatusForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !form
            .csrf_token
            .as_deref()
            .is_some_and(|csrf| state.cookies.valid_csrf(&headers, csrf))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(code) => return deny(code),
    };
    let repo = PgTextIssues::new(state.accounts.pool().clone());
    let updated = repo
        .update_status(
            actor,
            book_id,
            issue_id,
            &form.status,
            form.resolution_note
                .as_deref()
                .filter(|value| !value.is_empty()),
        )
        .await;
    match updated {
        Ok(StatusMutation::Changed | StatusMutation::Replayed) => {
            private_response(Redirect::to(&format!("/me/books/{book_id}/issues")), &[])
        }
        Ok(StatusMutation::NotFound) => deny(StatusCode::NOT_FOUND),
        Err(IssueError::Conflict) => private_response(
            Redirect::to(&format!("/me/books/{book_id}/issues?error=revision")),
            &[],
        ),
        Err(err) => deny(status(err)),
    }
}

#[cfg(test)]
mod destination_tests {
    use super::{issue_destination, issue_status_options};

    #[test]
    fn status_options_preserve_the_current_issue_state() {
        for value in ["new", "in_review", "fixed", "rejected"] {
            let options = issue_status_options(value);
            assert_eq!(options.matches(" selected").count(), 1);
            assert!(options.contains(&format!(r#"value="{value}" selected"#)));
        }
    }

    #[test]
    fn s047_public_return_is_strict_without_open_redirect() {
        assert_eq!(
            issue_destination(101, "sent", Some("1")),
            "/reader/101?issue=sent#text-issues"
        );
        assert_eq!(
            issue_destination(101, "repeat", Some("1")),
            "/reader/101?issue=repeat#text-issues"
        );
        assert_eq!(issue_destination(101, "sent", None), "/read/101?issue=sent");
        assert_eq!(
            issue_destination(101, "sent", Some("//external.example")),
            "/read/101?issue=sent"
        );
    }
}
