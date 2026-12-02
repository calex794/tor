//! AUTH-READ: prepare owner guest settings without enabling restricted reading.
use super::super::{book_registration_http, deny, session_user, AuthState};
use crate::{auth_cookies::private_response, author_pages, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::post,
    Router,
};
use serde::Deserialize;
use tor_books::{repositories::postgres::ManagedGuestReading, services::authoring::AuthorError};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GuestForm {
    guest_read_mode: String,
    guest_open_through_chapter_no: String,
    guest_preview_percent: String,
    expected_revision: i64,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route("/me/books/{id}/settings/guest-reading", post(save))
}

pub(super) fn render_form(id: i64, current: ManagedGuestReading, csrf: &str) -> String {
    let fields = author_pages::guest_reading_fields(current.policy);
    format!(
        r#"<form class="author-editor__form" method="post" action="/me/books/{id}/settings/guest-reading">
{fields}
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="expected_revision" value="{}">
<div class="author-editor__actions"><button class="ui-button" type="submit">Сохранить параметры гостевого чтения</button></div>
</form>"#,
        pages::escape_html(csrf),
        current.revision
    )
}

async fn save(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<GuestForm>,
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
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let requested = match book_registration_http::guest_policy(
        Some(&form.guest_read_mode),
        Some(&form.guest_open_through_chapter_no),
        Some(&form.guest_preview_percent),
    ) {
        Ok(policy) => policy,
        Err(_) => return deny(StatusCode::BAD_REQUEST),
    };
    match state
        .authoring
        .prepare_guest_reading(actor, &digest, id, form.expected_revision, requested)
        .await
    {
        Ok(_) => private_response(Redirect::to(&format!("/me/books/{id}/settings")), &[]),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Forbidden) => deny(StatusCode::FORBIDDEN),
        Err(AuthorError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Conflict) => deny(StatusCode::CONFLICT),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_contracts::guest_reading::GuestReadingPolicy;

    #[test]
    fn editor_shares_fields_preserves_prepared_values_and_never_grants_indexing() {
        let current = ManagedGuestReading {
            policy: GuestReadingPolicy::from_db("open", 17, 30).unwrap(),
            revision: 3,
        };
        let html = render_form(42, current, "<csrf>");
        assert!(html.contains("name=\"expected_revision\" value=\"3\""));
        assert!(html.contains("name=\"csrf_token\" value=\"&lt;csrf&gt;\""));
        assert!(html.contains("step=\"1\" value=\"17\""));
        assert!(html.contains("value=\"30\" selected"));
        assert!(html.contains("value=\"login_preview\" disabled"));
        assert!(!html.contains("seo_index_owner"));
        assert!(!html.contains("seo_enabled"));
        assert!(!html.contains("<details"));
    }
}
