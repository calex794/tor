//! S028 / TEAM-01: Book-owner assignment command; form UI follows TEAM-05.
use super::{session_failure, team_error, TeamState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use tor_accounts::services::security::session_token_digest;
use tor_books::services::translation_teams::{TeamAssignmentChange, TeamAssignmentService};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AssignmentForm {
    // Zero is the explicit "no Team" choice, not a Team ID.
    expected_team_id: i64,
    target_team_id: i64,
    #[serde(default)]
    confirm_transfer: bool,
    csrf_token: String,
}

pub(super) async fn save(
    State(state): State<TeamState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<AssignmentForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return session_failure(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let user_id = match state.accounts.active_session_user(&digest).await {
        Ok(Some(id)) => id,
        Ok(None) => return session_failure(StatusCode::UNAUTHORIZED),
        Err(_) => return session_failure(StatusCode::SERVICE_UNAVAILABLE),
    };
    let change = TeamAssignmentChange {
        expected_team_id: (form.expected_team_id != 0).then_some(form.expected_team_id),
        target_team_id: (form.target_team_id != 0).then_some(form.target_team_id),
        confirm_transfer: form.confirm_transfer,
    };
    match TeamAssignmentService::new(state.books.clone())
        .assign_owned(user_id, &digest, book_id, change)
        .await
    {
        Ok(()) => private_response(
            Redirect::to(&format!("/me/books/{book_id}/settings?tab=team")),
            &[],
        ),
        Err(error) => team_error(error),
    }
}
