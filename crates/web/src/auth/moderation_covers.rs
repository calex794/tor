//! MOD-COVER-01: the site moderator's private cover candidate queue.
//! Processed variants are not attached until an audited moderator decision.
use super::{deny, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{DefaultBodyLimit, Form, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::cover_review::{CoverReviewError, PendingCoverReview, PgCoverReview};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CoverQueueQuery {
    before: Option<i64>,
    q: Option<String>,
    kind: Option<String>,
    level: Option<String>,
    wait: Option<String>,
}

/// Keep search and the three independent queue filters together.
struct CoverQueueFilters<'a> {
    search: Option<&'a str>,
    kind: Option<&'a str>,
    level: Option<&'a str>,
    wait: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CoverDecisionForm {
    csrf_token: String,
    expected_slot_revision: i64,
    action: String,
    reason: Option<String>,
    confirmed: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/moderation/covers", get(page))
        .route("/moderation/covers/{id}/preview", get(preview))
        .route("/moderation/covers/{id}/decision", post(decide))
        .route("/moderation/books/{id}/cover-history", get(history))
        .route(
            "/moderation/books/{id}/cover-withdraw",
            post(submit_withdrawal).layer(DefaultBodyLimit::max(4096)),
        )
}

fn error_code(err: CoverReviewError) -> StatusCode {
    match err {
        CoverReviewError::Denied => StatusCode::FORBIDDEN,
        CoverReviewError::Missing => StatusCode::NOT_FOUND,
        CoverReviewError::Invalid => StatusCode::BAD_REQUEST,
        CoverReviewError::Stale => StatusCode::CONFLICT,
        CoverReviewError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

fn session(state: &AuthState, headers: &HeaderMap) -> Option<[u8; 32]> {
    state
        .cookies
        .session_token(headers)
        .map(|token| session_token_digest(&token))
}

fn queue_body(
    items: &[PendingCoverReview],
    count: i64,
    csrf: &str,
    registration_count: i64,
    deletion_count: i64,
    filters: CoverQueueFilters<'_>,
) -> String {
    let search = pages::escape_html(filters.search.unwrap_or(""));
    let kind = filters.kind.unwrap_or("");
    let level = filters.level.unwrap_or("");
    let selected = |tier: &str| if level == tier { " selected" } else { "" };
    let level_all = selected("");
    let level_basic = selected("basic");
    let level_adult = selected("adult");
    let level_pro = selected("pro_adult");
    let level_legacy = selected("legacy");
    let wait = filters.wait.unwrap_or("");
    let wait_selected = |bucket: &str| if wait == bucket { " selected" } else { "" };
    let wait_any = wait_selected("");
    let wait_recent = wait_selected("lt24");
    let wait_day = wait_selected("gte24");
    let wait_three = wait_selected("gte72");
    let first_selected = if kind == "first" { " selected" } else { "" };
    let replacement_selected = if kind == "replacement" {
        " selected"
    } else {
        ""
    };
    let all_selected = if kind.is_empty() { " selected" } else { "" };
    let mut cards = String::new();
    for item in items {
        let label = if item.expected_slot_revision == 0 {
            "Первая обложка"
        } else {
            "Замена обложки"
        };
        let title = pages::escape_html(&item.title);
        if !item.can_review {
            write!(
                cards,
                r#"<article class="admin-record"><h2>{title}</h2><p>Книга #{} · {label} · Кандидат #{}</p><p>Это ваша заявка. Её должен рассмотреть другой модератор.</p></article>"#,
                item.book_id, item.id
            )
            .expect("String");
            continue;
        }
        write!(
            cards,
            r#"<article class="admin-record"><h2>{title}</h2>
            <p>Книга #{book} · {label} · Кандидат #{review}
            · Загрузил пользователь #{actor}</p>
            <img src="/moderation/covers/{review}/preview"
                width="152" height="228" loading="lazy"
                alt="Приватный предпросмотр кандидата">
            <details class="moderation-review-confirm" open>
            <summary>Проверить обложку #{review}</summary>
            <p>Проверьте приватный предпросмотр. Одобрение заменит
               публичную обложку; отказ оставит прежнюю версию.</p>
            <form method="post" action="/moderation/covers/{review}/decision" class="admin-form">
              <input type="hidden" name="csrf_token" value="{csrf}">
              <input type="hidden" name="expected_slot_revision" value="{rev}">
              <label for="reason-{review}">Причина отказа (обязательна при отклонении)</label>
              <textarea class="ui-textarea" id="reason-{review}" name="reason" maxlength="2000" rows="2"></textarea>
              <div class="moderation-review-actions"><button class="ui-button" type="submit" name="action" value="approve">Продолжить одобрение</button>
              <button class="ui-button ui-button--ghost" type="submit" name="action" value="reject">Продолжить отказ</button>
            </div></form></details>
            <p><a href="/moderation/books/{book}/cover-history">
              История решений по обложке</a>
              · <a href="/moderation/books/{book}/history">Все решения по книге</a></p>
            </article>"#,
            book = item.book_id,
            review = item.id,
            actor = item.submitted_by_user_id,
            rev = item.expected_slot_revision,
        )
        .expect("String");
    }
    if items.is_empty() {
        cards.push_str(r#"<p class="admin-report-empty">Нет обложек на проверке.</p>"#);
    }
    if items.len() == 40
        && let Some(last) = items.last()
    {
        write!(
            cards,
            "<form method=\"get\" action=\"/moderation/covers\">
                 <input type=\"hidden\" name=\"before\" value=\"{}\">
                 <input type=\"hidden\" name=\"q\" value=\"{search}\">
                 <input type=\"hidden\" name=\"kind\" value=\"{kind}\">
                 <input type=\"hidden\" name=\"level\" value=\"{level}\">
                 <input type=\"hidden\" name=\"wait\" value=\"{wait}\">
                 <button type=\"submit\">Следующая страница</button></form>",
            last.id
        )
        .expect("String");
    }
    format!(
        r#"<section class="me-page moderation-workspace"><div class="container">
              <h1>Модерация книг</h1>
              <nav class="moderation-queues" aria-label="Очереди модератора">
                <a href="/moderation/books/registrations">Регистрация ({registration_count})</a>
                <a href="/moderation/covers" aria-current="page">Обложки ({count})</a>
                <a href="/moderation/books/deletions">Удаление ({deletion_count})</a>
                <a href="/moderation/books/control">Контроль</a>
              </nav>
              <nav class="mod-tools" aria-label="Дополнительные разделы модерации">
                <a href="/moderation/books/reviews">Журнал рассмотренных заявок</a>
                <a href="/moderation/books/alerts">Сигналы ожидания</a>
                <a href="/moderation/layers/covers">Обложки пакетов</a>
              </nav>
              <form method="get" action="/moderation/covers" class="admin-report-filters">
                <div class="admin-report-field"><label for="cover-search">Поиск по названию или ID книги</label>
                <input class="ui-input" id="cover-search" name="q" maxlength="120" value="{search}">
                </div><div class="admin-report-field"><label for="cover-kind">Тип заявки</label>
                <select class="ui-select" id="cover-kind" name="kind">
                  <option value=""{all_selected}>Все обложки</option>
                  <option value="first"{first_selected}>Первичная обложка</option>
                  <option value="replacement"{replacement_selected}>Замена обложки</option>
                </select>
                </div><div class="admin-report-field"><label for="cover-level">Возрастная категория книги</label>
                <select class="ui-select" id="cover-level" name="level">
                  <option value=""{level_all}>Все уровни</option>
                  <option value="basic"{level_basic}>Без ограничений</option>
                  <option value="adult"{level_adult}>18+</option>
                  <option value="pro_adult"{level_pro}>21+</option>
                  <option value="legacy"{level_legacy}>Не указан</option>
                </select>
                </div><div class="admin-report-field"><label for="cover-wait">Время ожидания заявки</label>
                <select class="ui-select" id="cover-wait" name="wait">
                  <option value=""{wait_any}>Любое время</option>
                  <option value="lt24"{wait_recent}>До 24 часов</option>
                  <option value="gte24"{wait_day}>От 24 часов</option>
                  <option value="gte72"{wait_three}>От 72 часов</option>
                </select>
                </div><button class="ui-button" type="submit">Найти</button>
                <a class="ui-button ui-button--ghost" href="/moderation/covers">Сбросить</a>
              </form>
              <p>Обработанное изображение не становится публичным без отдельного решения.</p>
              {cards}</div></section>"#
    )
}

pub(super) async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<CoverQueueQuery>,
) -> Response {
    let Some(digest) = session(&state, &headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let administrator = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => actor.administrator,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let repo = PgCoverReview::new(state.accounts.pool().clone());
    let count = match repo.pending_count(&digest).await {
        Ok(count) => count,
        Err(error) => return deny(error_code(error)),
    };
    let registration_count = match state
        .accounts
        .moderation_registration_pending_count(&digest)
        .await
    {
        Ok(count) => count,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let deletion_count = match state
        .accounts
        .moderation_pending_deletion_count(&digest)
        .await
    {
        Ok(count) => count,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let items = match repo
        .pending_with_wait_age(
            &digest,
            query.before,
            query.q.as_deref(),
            query.kind.as_deref().filter(|kind| !kind.is_empty()),
            query.level.as_deref().filter(|level| !level.is_empty()),
            query.wait.as_deref().filter(|wait| !wait.is_empty()),
        )
        .await
    {
        Ok(items) => items,
        Err(error) => return deny(error_code(error)),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let content = queue_body(
        &items,
        count,
        &pages::escape_html(&csrf),
        registration_count,
        deletion_count,
        CoverQueueFilters {
            search: query.q.as_deref(),
            kind: query.kind.as_deref(),
            level: query.level.as_deref(),
            wait: query.wait.as_deref(),
        },
    );
    let mut response = private_response(
        pages::admin_shell::moderation_layout(
            administrator,
            "/moderation/covers",
            "Модерация обложек",
            "Закрытая очередь первой обложки и замен.",
            &content,
        ),
        &cookies,
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

pub(super) async fn preview(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let Some(digest) = session(&state, &headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => {}
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let repo = PgCoverReview::new(state.accounts.pool().clone());
    let candidate = match repo.preview(&digest, id).await {
        Ok(Some(value)) => value,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(error) => return deny(error_code(error)),
    };
    let Some(storage) = state.cover_preview_storage.as_ref() else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let data = match storage
        .get_bounded(&candidate.storage_key, 8 * 1024 * 1024)
        .await
    {
        Ok(data) => data,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let sha: [u8; 32] = Sha256::digest(&data).into();
    if sha != candidate.sha256 || i64::try_from(data.len()).ok() != Some(candidate.size_bytes) {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    }
    private_response(
        (
            [
                (header::CONTENT_TYPE, "image/webp"),
                (header::CACHE_CONTROL, "private, no-store"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            data,
        ),
        &[],
    )
}

pub(super) async fn decide(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<CoverDecisionForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(digest) = session(&state, &headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => {}
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let approve = match form.action.as_str() {
        "approve" => true,
        "reject" => false,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let confirmed = match super::moderation_confirm::was_confirmed(form.confirmed.as_deref()) {
        Ok(confirmed) => confirmed,
        Err(status) => {
            return super::moderation_books::decision_error(status, "/moderation/covers")
        }
    };
    if !confirmed {
        let reason = form.reason.as_deref().unwrap_or("").trim();
        if id <= 0
            || form.expected_slot_revision < 0
            || reason.len() > 2000
            || (!approve && reason.is_empty())
        {
            return super::moderation_books::decision_error(
                StatusCode::BAD_REQUEST,
                "/moderation/covers",
            );
        }
        return super::moderation_confirm::confirmation_page(
            super::moderation_confirm::ReviewIntent {
                kind: "cover",
                subject_id: id,
                revision: form.expected_slot_revision,
                action: &form.action,
                reason,
                csrf: &form.csrf_token,
            },
        );
    }
    let repo = PgCoverReview::new(state.accounts.pool().clone());
    let decision = repo
        .decide(
            &digest,
            id,
            form.expected_slot_revision,
            approve,
            form.reason.as_deref().unwrap_or(""),
        )
        .await;
    match decision {
        Ok(()) => private_response(Redirect::to("/moderation/covers"), &[]),
        Err(error) => {
            super::moderation_books::decision_error(error_code(error), "/moderation/covers")
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WithdrawForm {
    csrf_token: String,
    expected_slot_revision: i64,
    reason: String,
    confirmed: Option<String>,
    action: Option<String>,
}

pub(super) async fn submit_withdrawal(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<WithdrawForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(digest) = session(&state, &headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => {}
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    if form
        .action
        .as_deref()
        .is_some_and(|action| action != "withdraw")
    {
        return deny(StatusCode::BAD_REQUEST);
    }
    let reason = form.reason.trim();
    let back = format!("/moderation/books/{book_id}/cover-history");
    if book_id <= 0 || form.expected_slot_revision <= 0 || reason.is_empty() || reason.len() > 2000
    {
        return super::moderation_books::decision_error(
            StatusCode::BAD_REQUEST,
            "/moderation/covers",
        );
    }
    let confirmed = match super::moderation_confirm::was_confirmed(form.confirmed.as_deref()) {
        Ok(value) => value,
        Err(code) => return super::moderation_books::decision_error(code, "/moderation/covers"),
    };
    if !confirmed {
        return super::moderation_confirm::confirmation_page(
            super::moderation_confirm::ReviewIntent {
                kind: "cover_withdraw",
                subject_id: book_id,
                revision: form.expected_slot_revision,
                action: "withdraw",
                reason,
                csrf: &form.csrf_token,
            },
        );
    }
    let repository = PgCoverReview::new(state.accounts.pool().clone());
    let withdrawn = repository
        .withdraw_current(&digest, book_id, form.expected_slot_revision, reason)
        .await;
    match withdrawn {
        Ok(()) => private_response(Redirect::to(&back), &[]),
        Err(error) => {
            super::moderation_books::decision_error(error_code(error), "/moderation/covers")
        }
    }
}

pub(super) async fn history(
    State(state): State<AuthState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let Some(digest) = session(&state, &headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let administrator = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => actor.administrator,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let repo = PgCoverReview::new(state.accounts.pool().clone());
    let rows = match repo.private_history(&digest, book_id).await {
        Ok(rows) => rows,
        Err(error) => return deny(error_code(error)),
    };
    let active_revision = match repo.current_active(&digest, book_id).await {
        Ok(value) => value,
        Err(err) => return deny(error_code(err)),
    };
    let (csrf, csrf_cookies) = state.cookies.csrf_for_page(&headers);
    let withdrawal_form = active_revision.map_or_else(
        || "<p>Действующая обложка отсутствует.</p>".to_owned(),
        |revision| format!(
            r#"<section class="admin-record"><h2>Снять действующую обложку</h2>
             <p>Книга останется опубликованной, на сайте появится заглушка.
             Старые публичные копии передаются отдельной системе очистки.</p>
             <form method="post" action="/moderation/books/{book_id}/cover-withdraw" class="admin-form">
             <input type="hidden" name="csrf_token" value="{}">
             <input type="hidden" name="expected_slot_revision" value="{revision}">
             <label for="cover-withdraw-reason">Причина снятия (обязательна)</label>
             <textarea class="ui-textarea" id="cover-withdraw-reason" name="reason" maxlength="2000" required></textarea>
             <button class="ui-button ui-button--ghost" type="submit">Продолжить снятие обложки</button></form></section>"#,
            pages::escape_html(&csrf)
        ),
    );
    let mut entries = String::new();
    for row in rows {
        let reason = pages::escape_html(row.reason.as_deref().unwrap_or("—"));
        let moderator_name = pages::escape_html(&row.reviewer_name);
        write!(
            entries,
            "<li class=\"admin-record\"><strong>Заявка #{} · вариант #{}</strong><div class=\"admin-record__meta\"><p>Рассмотрел: {moderator_name} (модератор #{})</p><p>Решение: {} · {}</p><p>Причина: {reason}</p></div></li>",
            row.request_id,
            row.job_id,
            row.reviewer_user_id,
            pages::escape_html(&row.outcome),
            super::moderation_books::format_decision_time(row.decided_unix),
        )
        .expect("String");
    }
    let html = pages::admin_shell::moderation_layout(
        administrator,
        "/moderation/covers",
        "История обложек",
        "Доступно только модерации сайта.",
        &format!(
            "<section class=\"me-page moderation-workspace\"><div class=\"container\">
            <h1>История обложек книги #{book_id}</h1>
            {withdrawal_form}<ol class=\"admin-record-list\">{entries}</ol><a href=\"/moderation/covers\">Очередь обложек</a>
            </div></section>"
        ),
    );
    private_response(html, &csrf_cookies)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cover_queue_escapes_titles_and_never_leaks_s3_keys() {
        let rows = vec![PendingCoverReview {
            id: 9,
            book_id: 2,
            title: "<script>bad</script>".into(),
            job_id: 38,
            submitted_by_user_id: 13,
            expected_slot_revision: 0,
            can_review: true,
        }];
        let html = queue_body(
            &rows,
            1,
            "csrf",
            2,
            3,
            CoverQueueFilters {
                search: None,
                kind: None,
                level: None,
                wait: None,
            },
        );
        assert!(html.contains("&lt;script&gt;bad&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("/moderation/covers/9/preview"));
        assert!(html.contains("Первая обложка"));
        assert!(html.contains("moderation-review-confirm"));
        assert!(html.contains("name=\"kind\""));
        assert!(html.contains("name=\"level\""));
        assert!(html.contains("name=\"wait\""));
        assert!(html.contains("Регистрация (2)"));
        assert!(html.contains("Удаление (3)"));
        assert!(!html.contains("staging/covers/"));
        let response = private_response(axum::response::Html(html), &[]);
        assert_eq!(
            response.headers()[axum::http::header::CONTENT_TYPE],
            "text/html; charset=utf-8",
            "moderator queue must render functional forms in Chromium"
        );
    }
}
