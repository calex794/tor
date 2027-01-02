//! S049: complaint about a published Book, separate from shared recommendations.
use super::{deny, page, session_user, status, ShareState};
use axum::{
    extract::{Form, OriginalUri, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::generate_session_token;
use tor_social::repositories::book_content_reports::PgBookContentReports;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submitted {
    sent: Option<String>,
    comment_id: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReportForm {
    csrf_token: String,
    command_key: String,
    comment_id: Option<i64>,
    reason: String,
    details: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DecisionForm {
    csrf_token: String,
    decision: String,
    note: String,
}

fn store(s: &ShareState) -> PgBookContentReports {
    PgBookContentReports::new(s.accounts.pool().clone())
}

pub(super) async fn form(
    State(s): State<ShareState>,
    Path(id): Path<i64>,
    Query(query): Query<Submitted>,
    headers: HeaderMap,
) -> Response {
    let digest = match session_user(&s, &headers).await {
        Ok(digest) => digest,
        Err(error) => return deny(error),
    };
    let title = match store(&s).reportable_title(&digest, id).await {
        Ok(title) => title,
        Err(error) => return deny(status(error)),
    };
    if let Some(comment_id) = query.comment_id {
        match store(&s).reportable_comment(id, comment_id).await {
            Ok(true) => {}
            Ok(false) => return deny(StatusCode::NOT_FOUND),
            Err(error) => return deny(status(error)),
        }
    }
    let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
    let sent = if query.sent.as_deref() == Some("1") {
        "<p role=\"status\">Жалоба зарегистрирована.</p>"
    } else {
        ""
    };
    let body = format!(
        r#"<section class="section book-share-page"><div class="container">
        <header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Пожаловаться на книгу или комментарий</h1><a href="/books/{id}">{}</a></div></header>
        <div class="ui-form-panel"><p class="auth-form__help">Обращение рассматривает администратор сайта. Отправка ничего не скрывает автоматически.</p>
        {sent}
        <form method="post" action="/books/{id}/report" class="auth-form">
        <label for="book-report-reason">Причина</label>
        <select name="reason" required id="book-report-reason" class="ui-select">
        <option value="spam">Спам</option>
        <option value="abuse">Оскорбления или угрозы</option>
        <option value="misleading">Недостоверное описание</option>
        <option value="other">Другое</option>
        </select>
        <label for="book-report-details">Подробности</label>
        <textarea name="details" maxlength="500" id="book-report-details" rows="4" class="ui-textarea"></textarea>
        {}
        <input type="hidden" name="command_key" value="{}">
        <input type="hidden" name="csrf_token" value="{}">
        <button type="submit" class="ui-button ui-button--primary">Отправить жалобу</button></form>
        <p><a class="ui-button ui-button--ghost" href="/books/{id}">Вернуться к книге</a></p>
        </div></div></section>"#,
        super::escape_html(&title),
        query
            .comment_id
            .map_or_else(String::new, |comment_id| format!(
                r#"<input type="hidden" name="comment_id" value="{comment_id}">"#
            )),
        generate_session_token(),
        super::escape_html(&csrf),
    );
    page("Жалоба на книгу", &body, &cookies)
}

pub(super) async fn submit(
    State(s): State<ShareState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ReportForm>,
) -> Response {
    if !s.cookies.same_origin(&headers) || !s.cookies.valid_csrf(&headers, &form.csrf_token) {
        return deny(StatusCode::FORBIDDEN);
    }
    let digest = match session_user(&s, &headers).await {
        Ok(digest) => digest,
        Err(error) => return deny(error),
    };
    let result = if let Some(comment_id) = form.comment_id {
        store(&s)
            .submit_comment(
                &digest,
                id,
                comment_id,
                &form.reason,
                &form.details,
                &form.command_key,
            )
            .await
    } else {
        store(&s)
            .submit(&digest, id, &form.reason, &form.details, &form.command_key)
            .await
    };
    match result {
        Ok(_) => super::private_response(Redirect::to(&format!("/books/{id}/report?sent=1")), &[]),
        Err(error) => deny(status(error)),
    }
}

pub(super) async fn queue(
    State(s): State<ShareState>,
    Query(query): Query<super::review_inbox::ReviewQuery>,
    headers: HeaderMap,
) -> Response {
    let digest = match session_user(&s, &headers).await {
        Ok(digest) => digest,
        Err(error) => return deny(error),
    };
    if query.has_unified_fields() {
        return super::review_inbox::queue(&s, &headers, &digest, query).await;
    }
    let reports = match store(&s).pending(&digest, 50).await {
        Ok(reports) => reports,
        Err(error) => return deny(status(error)),
    };
    let history = match store(&s)
        .review_history(&digest, query.history_before, 25)
        .await
    {
        Ok(history) => history,
        Err(error) => return deny(status(error)),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
    let mut body = String::from(
        r#"<header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Жалобы на книги и комментарии</h1><p class="ui-page-header__text">Только администратор сайта рассматривает жалобы на книги и комментарии.
        Решение по жалобе само по себе не скрывает контент.</p></div></header>"#,
    );
    if reports.is_empty() {
        body.push_str("<p class=\"review-queue__empty\">Ожидающих жалоб нет.</p>");
    }
    for item in reports {
        let hide_button = if item.comment_id.is_some() {
            r#"<button class="ui-button ui-button--ghost" type="submit" name="decision" value="hide_comment">Скрыть комментарий</button>"#
        } else {
            ""
        };
        write!(
            body,
            r#"<article class="me-now-card review-queue__record">
            <h2>Жалоба #{}</h2>
            <p>Книга #{} · {} · заявитель #{}</p><p>Причина: {}</p><p>Комментарий: {}</p>
            <form class="review-queue__form" method="post" action="/odmen/book-reports/{}/decision">
            <input type="hidden" name="csrf_token" value="{}">
            <label>Комментарий решения
            <input class="ui-input" name="note" maxlength="500" required></label>
            <div class="ui-form-actions"><button class="ui-button ui-button--primary" type="submit" name="decision" value="reviewed">Признать обоснованной</button>
            <button class="ui-button ui-button--ghost" type="submit" name="decision" value="dismissed">Отклонить</button>
            {hide_button}
            </div></form></article>"#,
            item.id,
            item.book_id,
            item.comment_id.map_or_else(
                || "Жалоба на книгу".to_owned(),
                |id| format!("Комментарий #{id}")
            ),
            item.reporter_id,
            super::escape_html(&item.reason),
            super::escape_html(&item.details),
            item.id,
            super::escape_html(&csrf),
        )
        .expect("bounded S049 Book report markup");
    }
    body.push_str(
        "<section class=\"review-queue__history\" aria-label=\"История решений\"><h2 class=\"ui-section-header__title\">История решений</h2>",
    );
    if history.items.is_empty() {
        body.push_str("<p class=\"review-queue__empty\">История решений пока пуста.</p>");
    }
    for item in history.items {
        let target = item.comment_id.map_or_else(
            || "Жалоба на книгу".to_owned(),
            |id| format!("Комментарий #{id}"),
        );
        write!(
            body,
            r#"<article class="me-now-card review-queue__record">
            <h3>Решение по жалобе #{}</h3>
            <p>Книга #{} · {} · сотрудник #{}</p>
            <p>Решение: {} · действие: {} · UTC {}</p>
            <p>Обоснование: {}</p></article>"#,
            item.report_id,
            item.book_id,
            target,
            item.reviewer_id,
            super::escape_html(&item.decision),
            super::escape_html(&item.moderation_action),
            super::escape_html(&item.decided_utc),
            super::escape_html(&item.note),
        )
        .expect("bounded S049 immutable review history markup");
    }
    if let Some(next) = history.next_cursor {
        write!(
            body,
            r#"<p><a class="ui-button ui-button--ghost" href="/odmen/book-reports?history_before={next}">Более ранние решения</a></p>"#,
        )
        .expect("bounded S049 history cursor");
    }
    body.push_str("</section>");
    super::admin_page(
        "/odmen/book-reports",
        "Рассмотрение жалоб на книги",
        &body,
        &cookies,
    )
}

pub(super) async fn decide(
    State(s): State<ShareState>,
    Path(report_id): Path<i64>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Form(form): Form<DecisionForm>,
) -> Response {
    if !s.cookies.same_origin(&headers) || !s.cookies.valid_csrf(&headers, &form.csrf_token) {
        return deny(StatusCode::FORBIDDEN);
    }
    let digest = match session_user(&s, &headers).await {
        Ok(digest) => digest,
        Err(error) => return deny(error),
    };
    match store(&s)
        .decide(&digest, report_id, &form.decision, &form.note)
        .await
    {
        Ok(()) => super::private_response(
            Redirect::to(super::review_inbox::decision_destination(
                &uri,
                "/odmen/book-reports",
                false,
            )),
            &[],
        ),
        Err(error) => deny(status(error)),
    }
}
