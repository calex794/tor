//! S049: administrator queue for reports about free-chapter edition comments.
use super::{deny, session_user, status, ShareState};
use axum::{
    extract::{Form, OriginalUri, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write;
use tor_social::repositories::free_comment_reviews::PgFreeCommentReviews;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct QueueQuery {
    history_before: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DecisionForm {
    csrf_token: String,
    decision: String,
    note: String,
}

fn store(s: &ShareState) -> PgFreeCommentReviews {
    PgFreeCommentReviews::new(s.accounts.pool().clone())
}

pub(super) async fn queue(
    State(s): State<ShareState>,
    Query(query): Query<QueueQuery>,
    headers: HeaderMap,
) -> Response {
    let digest = match session_user(&s, &headers).await {
        Ok(digest) => digest,
        Err(code) => return deny(code),
    };
    let pending = match store(&s).pending(&digest, 50).await {
        Ok(items) => items,
        Err(error) => return deny(status(error)),
    };
    let history = match store(&s).history(&digest, query.history_before, 25).await {
        Ok(history) => history,
        Err(error) => return deny(status(error)),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
    let mut body = String::from(
        r#"<header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Жалобы на комментарии бесплатных глав</h1><p class="ui-page-header__text">Доступно только администратору. Признание жалобы обоснованной
        не скрывает комментарий. Отдельное действие «Скрыть комментарий»
        затрагивает только точную редакцию, не главу или права чтения.</p></div></header>
        <nav class="review-queue__nav" aria-label="Связанный раздел"><a class="ui-button ui-button--ghost" href="/odmen/free-comment-appeals">Апелляции на скрытие комментариев</a></nav>"#,
    );
    if pending.is_empty() {
        body.push_str("<p class=\"review-queue__empty\">Ожидающих жалоб нет.</p>");
    }
    for item in pending {
        write!(
            body,
            r#"<article class="me-now-card review-queue__record">
            <h2>Жалоба #{}</h2>
            <p>Глава #{} · редакция #{} · комментарий #{} · заявитель #{}</p>
            <p>Причина: {}</p><p>Описание: {}</p>
            <blockquote>{}</blockquote>
            <form class="review-queue__form" method="post" action="/odmen/free-comment-reports/{}/decision">
            <input type="hidden" name="csrf_token" value="{}">
            <label>Мотивировка решения <input class="ui-input" name="note" maxlength="500" required></label>
            <div class="ui-form-actions"><button class="ui-button ui-button--primary" type="submit" name="decision" value="reviewed">Признать обоснованной</button>
            <button class="ui-button ui-button--ghost" type="submit" name="decision" value="dismissed">Отклонить</button>
            <button class="ui-button ui-button--ghost" type="submit" name="decision" value="hide_comment">Скрыть комментарий</button>
            </div></form></article>"#,
            item.id,
            item.chapter_id,
            item.version_id,
            item.comment_id,
            item.reporter_id,
            super::escape_html(&item.reason),
            super::escape_html(&item.details),
            super::escape_html(&item.comment_body),
            item.id,
            super::escape_html(&csrf),
        )
        .expect("bounded S049 free comment review");
    }
    body.push_str(
        "<section class=\"review-queue__history\" aria-label=\"История решений\"><h2 class=\"ui-section-header__title\">История решений</h2>",
    );
    if history.rows.is_empty() {
        body.push_str("<p class=\"review-queue__empty\">Решений пока нет.</p>");
    }
    for item in history.rows {
        write!(
            body,
            r#"<article class="me-now-card review-queue__record"><h3>Жалоба #{}</h3>
            <p>Комментарий #{} · администратор #{}</p>
            <p>Решение: {} · действие: {} · UTC {}</p><p>Мотивировка: {}</p></article>"#,
            item.report_id,
            item.comment_id,
            item.reviewer_id,
            super::escape_html(&item.decision),
            super::escape_html(&item.moderation_action),
            super::escape_html(&item.decided_at),
            super::escape_html(&item.note),
        )
        .expect("bounded S049 free review history");
    }
    if let Some(cursor) = history.before {
        write!(
            body,
            r#"<p><a class="ui-button ui-button--ghost" href="/odmen/free-comment-reports?history_before={cursor}">
            Более ранние решения</a></p>"#
        )
        .expect("bounded S049 free review cursor");
    }
    body.push_str("</section>");
    super::admin_page(
        "/odmen/free-comment-reports",
        "Жалобы на комментарии бесплатных глав",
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
        Err(code) => return deny(code),
    };
    match store(&s)
        .decide(&digest, report_id, &form.decision, &form.note)
        .await
    {
        Ok(()) => super::private_response(
            Redirect::to(super::review_inbox::decision_destination(
                &uri,
                "/odmen/free-comment-reports",
                false,
            )),
            &[],
        ),
        Err(error) => deny(status(error)),
    }
}
