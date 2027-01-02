use super::{
    email_confirmation, notification_settings, password_change, password_reset, profile_http,
    session_security, AuthState,
};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use crate::pages::account::settings::SettingsTab;

#[derive(Deserialize)]
struct SettingsQuery {
    tab: Option<String>,
    after: Option<i64>,
}

async fn settings_page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    query: Result<Query<SettingsQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Ok(Query(query)) = query else {
        return super::deny(StatusCode::BAD_REQUEST);
    };
    match SettingsTab::parse(query.tab.as_deref()) {
        Some(SettingsTab::Profile) => profile_http::page(State(state), headers).await,
        Some(SettingsTab::Security) => session_security::page(State(state), headers).await,
        Some(SettingsTab::Notifications) => notification_settings::page(State(state), headers).await,
        Some(tab @ (SettingsTab::Recommendations | SettingsTab::Exclusions)) => {
            if query.after.is_some_and(|id| id <= 0) {
                return super::deny(StatusCode::BAD_REQUEST);
            }
            crate::recommendation_http::settings_page(
                crate::recommendation_http::Runtime::new(state.accounts.clone(), state.cookies.clone()),
                headers, query.after, tab,
            ).await
        }
        None => super::deny(StatusCode::BAD_REQUEST),
    }
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/assets/account-reset.js", get(password_reset::script))
        .route(
            "/assets/account-email-confirm.js",
            get(email_confirmation::script),
        )
        .route(
            "/confirm-email",
            get(email_confirmation::page).post(email_confirmation::confirm),
        )
        .route(
            "/me/email-confirmation/resend",
            post(email_confirmation::resend),
        )
        .route(
            "/me/security/sessions",
            get(session_security::page).post(session_security::revoke),
        )
        .route("/api/v1/me/password", post(password_change::api_submit))
        .route(
            "/forgot-password",
            get(password_reset::request_page).post(password_reset::request),
        )
        .route(
            "/reset-password",
            get(password_reset::confirm_page).post(password_reset::confirm),
        )
        .route(
            "/me/settings",
            get(settings_page).post(profile_http::submit),
        )
        .route(
            "/api/v1/me",
            get(profile_http::api_get).patch(profile_http::api_patch),
        )
        .route(
            "/me/notification-settings",
            get(notification_settings::page).post(notification_settings::save),
        )
        .route(
            "/me/notification-email/request",
            post(notification_settings::request_email_proof),
        )
        .route(
            "/me/notification-email/confirm",
            post(notification_settings::confirm_email_proof),
        )
        .route(
            "/me/notification-email/revoke",
            post(notification_settings::revoke_email_consent),
        )
}
