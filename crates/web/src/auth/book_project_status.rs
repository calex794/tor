//! S020: editorial work status, never the book's public visibility.
use super::{book_titles::settings_header, deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::fmt::Write as _;
use tor_books::{
    repositories::postgres::OwnedProjectStatus,
    services::{authoring::AuthorError, book_registration::ProjectDetails},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StatusForm {
    project_status: String,
    project_vk_url: Option<String>,
    project_telegram_url: Option<String>,
    project_comment: Option<String>,
    expected_revision: i64,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route(
        "/me/books/{id}/settings/project-status",
        get(edit).post(save),
    )
}

/// Same protected POST on the publication pane and the legacy standalone URL.
pub(super) fn property_form(id: i64, book: &OwnedProjectStatus, csrf: &str) -> String {
    let mut choices = String::new();
    for (value, label) in [
        ("", "Не указан"),
        ("planned", "Планируется"),
        ("ongoing", "В процессе"),
        ("paused", "Приостановлен"),
        ("completed", "Завершён"),
    ] {
        // Preserve a legacy value without offering it as a new choice.
        if matches!(value, "" | "planned") && book.status != value {
            continue;
        }
        let selected = if book.status == value {
            " selected"
        } else {
            ""
        };
        write!(
            choices,
            "<option value=\"{value}\"{selected}>{label}</option>"
        )
        .expect("String");
    }
    let details = crate::author_pages::project_details_fields(&book.details);
    let csrf = pages::escape_html(csrf);
    let revision = book.revision;
    format!(
        r#"<form class="auth-form bp-project-form" data-property-save-form method="post" action="/me/books/{id}/settings/project-status">
      <input type="hidden" name="csrf_token" value="{csrf}">
      <input type="hidden" name="expected_revision" value="{revision}">
      <h2>Состояние работы</h2>
      <label for="project-status">Статус перевода</label>
      <select class="ui-select" id="project-status" name="project_status">{choices}</select>
      <details class="bp-project-links"><summary>Ссылки и комментарий проекта</summary>
        <div class="author-editor__fields">{details}</div>
      </details>
      <div class="ui-form-actions"><button class="ui-button" type="submit" data-property-save>Сохранить</button>
      <button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button></div>
    </form>"#
    )
}

fn render(id: i64, book: &OwnedProjectStatus, csrf: &str) -> Html<String> {
    let header = settings_header(id, "Состояние проекта", &book.title);
    let navigation = pages::account_navigation(&format!("/me/books/{id}"), csrf);
    let fields = property_form(id, book, csrf);
    let content = format!(
        r#"<section class="me-page author-workspace author-editor book-property-editor">
<div class="container account-layout">{navigation}
  <div class="account-main">{header}{fields}</div>
</div></section>"#
    );
    pages::private_account_layout("Состояние проекта", "Редакторские настройки.", &content)
}

pub(super) async fn edit(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let book = match state.authoring.manageable_project_status(actor, id).await {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(render(id, &book, &csrf), &cookies)
}

pub(super) async fn save(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<StatusForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let details = match (
        form.project_vk_url.as_deref(),
        form.project_telegram_url.as_deref(),
        form.project_comment.as_deref(),
    ) {
        (None, None, None) => None,
        (Some(vk), Some(telegram), Some(comment)) => {
            match ProjectDetails::parse(vk, telegram, comment) {
                Ok(details) => Some(details),
                Err(_) => return deny(StatusCode::BAD_REQUEST),
            }
        }
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    match state
        .authoring
        .update_project_details(
            actor,
            id,
            form.expected_revision,
            &form.project_status,
            details.as_ref(),
        )
        .await
    {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings#bp-release")),
            &[],
        ),
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Missing | AuthorError::Forbidden) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn s020_status_form_escapes_title_and_has_no_visibility_switch() {
        let book = OwnedProjectStatus {
            title: "<script>alert(1)</script>".to_owned(),
            status: "paused".to_owned(),
            revision: 2,
            details: ProjectDetails::parse(
                "https://vk.com/club1",
                "https://t.me/project",
                "</textarea><script>alert(2)</script>",
            )
            .unwrap(),
        };
        let page = render(77, &book, "csrf").0;
        assert!(page.contains("&lt;script&gt;"));
        assert!(!page.contains("<script>alert(1)</script>"));
        assert!(page.contains("value=\"paused\" selected"));
        assert!(page.contains("name=\"expected_revision\" value=\"2\""));
        assert!(page.contains("value=\"https://vk.com/club1\""));
        assert!(page.contains("value=\"https://t.me/project\""));
        assert!(page.contains("&lt;/textarea&gt;&lt;script&gt;alert(2)&lt;/script&gt;"));
        assert!(!page.contains("name=\"visibility\""));
        assert!(!page.contains("name=\"access_level\""));
    }
}
