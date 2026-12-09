//! AUTH-READ: owner preparation and one explicitly admitted existing-book pilot.
use super::super::{book_registration_http, deny, session_user, AuthState};
use crate::{
    auth_cookies::private_response, author_pages, guest_reading_pilot::GuestReadingPilot, pages,
};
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

pub(super) fn pilot_enabled(
    state: &AuthState,
    pilot: Option<axum::Extension<GuestReadingPilot>>,
    book_id: i64,
) -> bool {
    state.free_content.is_some() && pilot.is_some_and(|pilot| pilot.0.allows(book_id))
}

pub(super) fn render_form(
    id: i64,
    current: ManagedGuestReading,
    csrf: &str,
    pilot_enabled: bool,
) -> String {
    let fields = author_pages::guest_reading_fields_for_policy(current.policy, pilot_enabled);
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
    pilot: Option<axum::Extension<GuestReadingPilot>>,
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
    let result = if pilot_enabled(&state, pilot, id) {
        state
            .authoring
            .replace_guest_reading(&digest, id, form.expected_revision, requested)
            .await
    } else {
        state
            .authoring
            .prepare_guest_reading(actor, &digest, id, form.expected_revision, requested)
            .await
    };
    match result {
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
        let html = render_form(42, current, "<csrf>", false);
        assert!(html.contains("name=\"expected_revision\" value=\"3\""));
        assert!(html.contains("name=\"csrf_token\" value=\"&lt;csrf&gt;\""));
        assert!(html.contains("step=\"1\" value=\"17\""));
        assert!(html.contains("value=\"30\" selected"));
        assert!(html.contains("value=\"login_preview\" disabled"));
        assert!(!html.contains("seo_index_owner"));
        assert!(!html.contains("seo_enabled"));
        assert!(!html.contains("<details"));
    }

    #[test]
    fn admitted_editor_preserves_restricted_selection_and_can_return_to_open() {
        let current = ManagedGuestReading {
            policy: GuestReadingPolicy::from_db("login_preview", 10, 20).unwrap(),
            revision: 7,
        };
        let html = render_form(42, current, "csrf", true);
        assert!(html.contains("value=\"login_preview\" selected"));
        assert!(html.contains("value=\"open\">"));
        assert!(!html.contains("value=\"login_preview\" disabled"));
        assert!(html.contains("name=\"expected_revision\" value=\"7\""));
        assert!(!html.contains("name=\"seo_index_owner\""));
    }
}
