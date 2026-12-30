//! S049: private browser form for a visible free-chapter edition comment.
//! Reports carry only an exact E identifier and a reason, never the chapter text.
use super::{deny, page, session_user, status, ShareState};
use axum::{
    extract::{Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use tor_accounts::services::security::generate_session_token;
use tor_social::repositories::free_comment_reports::PgFreeCommentReports;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReportQuery {
    version_id: i64,
    sent: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReportForm {
    csrf_token: String,
    version_id: i64,
    command_key: String,
    reason: String,
    details: String,
}

fn store(s: &ShareState) -> PgFreeCommentReports {
    PgFreeCommentReports::new(s.accounts.pool().clone())
}

pub(super) async fn form(
    State(s): State<ShareState>,
    Path((chapter_id, comment_id)): Path<(i64, i64)>,
    Query(query): Query<ReportQuery>,
    headers: HeaderMap,
) -> Response {
    let digest = match session_user(&s, &headers).await {
        Ok(digest) => digest,
        Err(code) => return deny(code),
    };
    if let Err(error) = store(&s)
        .reportable(&digest, chapter_id, query.version_id, comment_id)
        .await
    {
        return deny(status(error));
    }
    let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
    let status = if query.sent.as_deref() == Some("1") {
        "<p class=\"ui-alert ui-alert--success\" role=\"status\">Жалоба зарегистрирована.</p>"
    } else {
        ""
    };
    let body = format!(
        r#"<section class="section auth-section context-action-page"><div class="container"><div class="auth-card">
        <h1 class="ui-page-header__title">Жалоба на комментарий</h1>
        <p class="ui-page-header__text">Бесплатная глава №{chapter_id} · опубликованная редакция №{} · комментарий №{comment_id}</p>
        <p>Жалоба не скрывает комментарий автоматически и не открывает платные редакции.</p>
        {status}<form class="auth-form" method="post" action="/reader/{chapter_id}/comments/{comment_id}/report">
        <div class="ui-form-field"><label for="report-reason">Причина</label><select class="ui-select" id="report-reason" name="reason" required>
        <option value="spam">Спам</option>
        <option value="abuse">Оскорбления или угрозы</option>
        <option value="misleading">Недостоверные сведения</option>
        <option value="other">Другое</option>
        </select></div>
        <div class="ui-form-field"><label for="report-details">Обоснование (необязательно)</label>
        <textarea class="ui-textarea" id="report-details" name="details" maxlength="500" rows="5"></textarea></div>
        <input type="hidden" name="version_id" value="{}">
        <input type="hidden" name="csrf_token" value="{}">
        <input type="hidden" name="command_key" value="{}">
        <button class="ui-button ui-button--primary" type="submit">Отправить жалобу</button>
        </form>
        <p class="auth-card__footer"><a href="/reader/{chapter_id}#chapter-comments">Вернуться к обсуждению</a></p>
        </div></div></section>"#,
        query.version_id,
        query.version_id,
        super::escape_html(&csrf),
        generate_session_token(),
    );
    page("Жалоба на комментарий к главе", &body, &cookies)
}

pub(super) async fn submit(
    State(s): State<ShareState>,
    Path((chapter_id, comment_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Form(form): Form<ReportForm>,
) -> Response {
    if !s.cookies.same_origin(&headers) || !s.cookies.valid_csrf(&headers, &form.csrf_token) {
        return deny(StatusCode::FORBIDDEN);
    }
    let digest = match session_user(&s, &headers).await {
        Ok(digest) => digest,
        Err(code) => return deny(code),
    };
    match store(&s)
        .submit(
            &digest,
            (chapter_id, form.version_id, comment_id),
            &form.reason,
            &form.details,
            &form.command_key,
        )
        .await
    {
        Ok(_) => super::private_response(
            Redirect::to(&format!(
                "/reader/{chapter_id}/comments/{comment_id}/report?version_id={}&sent=1",
                form.version_id
            )),
            &[],
        ),
        Err(error) => deny(status(error)),
    }
}
