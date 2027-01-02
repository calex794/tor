//! A-05 / NEwBOO moderation: bounded book queue and reversible hold only.
//! Never publish a draft, grant paid chapter access, or edit owner metadata.
use super::{deny, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
#[path = "moderation_decision_errors.rs"]
mod decision_errors;
pub(super) use decision_errors::decision_error;
mod card_metadata;
mod control;
#[path = "moderation_deletion_queue_render.rs"]
mod deletion_queue_render;
#[path = "moderation_book_history.rs"]
mod history;
mod legacy_control;
pub(super) use history::format_decision_time;
#[path = "moderation_overdue_inbox.rs"]
mod overdue_inbox;
use deletion_queue_render::{render_deletion_queue, DeletionQueueFilters};
use tor_accounts::repositories::moderation_card_info::{ModerationCardInfos, ModerationCardKind};
#[path = "moderation_registration.rs"]
mod registration;
use tor_accounts::{
    repositories::moderation_books::ModerationBooksError, services::security::session_token_digest,
};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PageQuery {
    before: Option<i64>,
    q: Option<String>,
    level: Option<String>,
    wait: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HoldForm {
    csrf_token: String,
    expected_hold: bool,
    new_hold: bool,
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VisibilityForm {
    csrf_token: String,
    expected_status: String,
    expected_revision: i64,
    new_status: String,
    confirmed: Option<String>,
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DeletionReviewForm {
    csrf_token: String,
    request_revision: i64,
    decision: String,
    #[serde(default)]
    reason: String,
    confirmed: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/moderation/books", get(home))
        .route("/moderation/books/control", get(page))
        .route("/moderation/books/{id}/hold", post(submit))
        .route("/moderation/books/{id}/visibility", post(submit_visibility))
        .route("/moderation/books/deletions", get(deletion_queue))
        .route("/moderation/books/{id}/deletion", post(review_deletion))
        .merge(history::router())
        .merge(registration::router())
        .merge(overdue_inbox::router())
}

pub(super) fn error_code(error: ModerationBooksError) -> StatusCode {
    match error {
        ModerationBooksError::Denied => StatusCode::FORBIDDEN,
        ModerationBooksError::Missing => StatusCode::NOT_FOUND,
        ModerationBooksError::Invalid => StatusCode::BAD_REQUEST,
        ModerationBooksError::Stale => StatusCode::CONFLICT,
        ModerationBooksError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

/// Open the workbench on real requests, never on emergency controls.
/// Gate the redirect itself by a live site-moderator session.
pub(super) async fn home(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => {}
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    // The queue read revalidates this session/role in PostgreSQL, rather than
    // treating a web-only role bit as sufficient authority.
    if let Err(error) = state
        .accounts
        .moderation_registration_pending_count(&digest)
        .await
    {
        return deny(error_code(error));
    }
    private_response(Redirect::to("/moderation/books/registrations"), &[])
}

pub(super) async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<control::ControlQuery>,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let administrator = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => actor.administrator,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let content = if administrator {
        let filters = match query.filters() {
            Ok(filters) => filters,
            Err(error) => return deny(error_code(error)),
        };
        let page = match state
            .accounts
            .administrator_book_control(&digest, filters)
            .await
        {
            Ok(page) => page,
            Err(error) => return deny(error_code(error)),
        };
        control::render(&page, &query, &csrf, state.cover_preview_storage.is_some())
    } else {
        let rows = match state.accounts.moderation_books(&digest, query.before).await {
            Ok(rows) => rows,
            Err(error) => return deny(error_code(error)),
        };
        legacy_control::render(&rows, &pages::escape_html(&csrf))
    };
    let mut response = private_response(
        pages::admin_shell::moderation_layout(
            administrator,
            "/moderation/books/control",
            "Модерация книг",
            "Контроль видимости и удержаний без изменения публикации и покупок.",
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

pub(super) async fn submit(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Query(query): Query<control::ControlQuery>,
    Form(form): Form<HoldForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let administrator = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => actor.administrator,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let return_path = if administrator {
        match query.return_path(id) {
            Ok(path) => path,
            Err(error) => return deny(error_code(error)),
        }
    } else {
        "/moderation/books/control".to_owned()
    };
    match state
        .accounts
        .moderate_book_hold_with_reason(
            &digest,
            id,
            form.expected_hold,
            form.new_hold,
            form.reason.as_deref(),
        )
        .await
    {
        Ok(()) => private_response(Redirect::to(&return_path), &[]),
        Err(error) => deny(error_code(error)),
    }
}

pub(super) async fn submit_visibility(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Query(query): Query<control::ControlQuery>,
    Form(form): Form<VisibilityForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let administrator = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => actor.administrator,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let return_path = if administrator {
        match query.return_path(id) {
            Ok(path) => path,
            Err(error) => return deny(error_code(error)),
        }
    } else {
        "/moderation/books/control".to_owned()
    };
    if form.new_status == "blocked"
        && super::moderation_confirm::require_confirmation(form.confirmed.as_deref()).is_err()
    {
        return decision_error(StatusCode::BAD_REQUEST, "/moderation/books/control");
    }
    match state
        .accounts
        .moderate_book_visibility_with_reason(
            &digest,
            id,
            form.expected_revision,
            &form.expected_status,
            &form.new_status,
            form.reason.as_deref(),
        )
        .await
    {
        Ok(_) => private_response(Redirect::to(&return_path), &[]),
        Err(error) => deny(error_code(error)),
    }
}

pub(super) async fn deletion_queue(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<PageQuery>,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let administrator = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => actor.administrator,
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let registration_count = match state
        .accounts
        .moderation_registration_pending_count(&digest)
        .await
    {
        Ok(count) => count,
        Err(error) => return deny(error_code(error)),
    };
    let cover_count = match tor_books::repositories::cover_review::PgCoverReview::new(
        state.accounts.pool().clone(),
    )
    .pending_count(&digest)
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
        Err(error) => return deny(error_code(error)),
    };
    let rows = match state
        .accounts
        .moderation_pending_deletions_with_wait_age(
            &digest,
            query.before,
            query.q.as_deref(),
            query.level.as_deref().filter(|level| !level.is_empty()),
            query.wait.as_deref().filter(|wait| !wait.is_empty()),
        )
        .await
    {
        Ok(rows) => rows,
        Err(error) => return deny(error_code(error)),
    };
    let infos = if administrator {
        let keys: Vec<_> = rows
            .iter()
            .map(|row| (row.book_id, row.request_revision))
            .collect();
        match state
            .accounts
            .admin_moderation_card_infos(&digest, ModerationCardKind::Deletion, &keys)
            .await
        {
            Ok(infos) => infos,
            Err(error) => return deny(error_code(error)),
        }
    } else {
        ModerationCardInfos::new()
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let content = render_deletion_queue(
        &rows,
        &csrf,
        registration_count,
        cover_count,
        deletion_count,
        DeletionQueueFilters {
            administrator,
            infos: &infos,
            preview_available: state.cover_preview_storage.is_some(),
            search: query.q.as_deref(),
            level: query.level.as_deref(),
            wait: query.wait.as_deref(),
        },
    );
    let mut response = private_response(
        pages::admin_shell::moderation_layout_with_counts(
            administrator,
            "/moderation/books/deletions",
            "Модерация удаления книг",
            "Одобрение заявок на обычное удаление книги.",
            &content,
            pages::admin_shell::AttentionCounts {
                registrations: Some(registration_count),
                covers: Some(cover_count),
                deletions: Some(deletion_count),
            },
        ),
        &cookies,
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

pub(super) async fn review_deletion(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<DeletionReviewForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => {}
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    if let Err(status) = super::moderation_confirm::require_confirmation(form.confirmed.as_deref())
    {
        return decision_error(status, "/moderation/books/deletions");
    }
    match state
        .accounts
        .moderate_ordinary_deletion(
            &digest,
            id,
            form.request_revision,
            &form.decision,
            &form.reason,
        )
        .await
    {
        Ok(()) => private_response(Redirect::to("/moderation/books/deletions"), &[]),
        Err(error) => decision_error(error_code(error), "/moderation/books/deletions"),
    }
}

#[cfg(test)]
mod tests {
    use super::legacy_control::render;
    use tor_accounts::repositories::moderation_books::ModerationBook;

    #[test]
    fn moderation_list_escapes_private_titles_and_keeps_author_publication() {
        let rows = vec![ModerationBook {
            id: 42,
            title: "<script>private</script>".into(),
            visibility: "draft".into(),
            visibility_status: "pending_moderation".into(),
            visibility_status_revision: 2,
            admin_hold: false,
            owner_user_id: None,
            approved_by_user_id: Some(17),
            approved_by_name: Some("<script>reviewer</script>".into()),
        }];
        let html = render(&rows, "csrf");
        assert!(html.contains("&lt;script&gt;private&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("Первичную регистрацию одобрил"));
        assert!(html.contains("&lt;script&gt;reviewer&lt;/script&gt;"));
        assert!(html.contains("/moderation/books/42/registration-history"));
        assert!(!html.contains("value=\"draft\""));
        assert!(html.contains("name=\"new_hold\" value=\"true\""));
        assert!(!html.contains("name=\"visibility\""));
        assert!(!html.contains("purchase_id"));
        assert!(html.contains("name=\"expected_status\" value=\"pending_moderation\""));
        assert!(html.contains("name=\"expected_revision\" value=\"2\""));
        assert!(html.contains("/moderation/books/42/visibility"));
        assert!(html.contains("class=\"moderation-control__confirm\""));
        assert!(html.contains("name=\"confirmed\" value=\"yes\""));
        assert!(html.contains("aria-label=\"История и обложка книги\""));
        assert!(!html.contains("name=\"access_level\""));
    }
}

#[cfg(test)]
mod deletion_queue_tests {
    use super::*;

    #[test]
    fn escapes_titles_and_never_trusts_client_actor_or_book_state() {
        let rows = vec![
            tor_accounts::repositories::moderation_books::ModerationDeletionRequest {
                book_id: 42,
                title: "<script>alert(1)</script>".into(),
                owner_user_id: 7,
                request_revision: 2,
            },
        ];
        let page = render_deletion_queue(
            &rows,
            "csrf",
            1,
            2,
            3,
            DeletionQueueFilters {
                administrator: false,
                infos: &ModerationCardInfos::new(),
                preview_available: false,
                search: None,
                level: None,
                wait: None,
            },
        );
        assert!(page.contains("&lt;script&gt;"));
        assert!(!page.contains("<script>"));
        assert!(page.contains("/moderation/books/42/deletion"));
        assert!(page.contains("Регистрация (1)"));
        assert!(page.contains("Обложки (2)"));
        assert!(page.contains("Удаление (3)"));
        assert!(page.contains("value=\"approve\""));
        assert!(page.contains("moderation-review-confirm"));
        assert!(page.contains("type=\"checkbox\" name=\"confirmed\" value=\"yes\" required"));
        assert!(!page.contains("Продолжить одобрение удаления"));
        assert!(page.contains("name=\"level\""));
        assert!(page.contains("name=\"wait\""));
        assert!(page.contains("value=\"reject\""));
        assert!(page.contains("name=\"request_revision\" value=\"2\""));
        let response = private_response(axum::response::Html(page), &[]);
        assert_eq!(
            response.headers()[axum::http::header::CONTENT_TYPE],
            "text/html; charset=utf-8",
            "moderator must receive parsed HTML, not text/plain"
        );
    }
}
