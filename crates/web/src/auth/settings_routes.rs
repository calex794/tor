use super::{
    email_confirmation, notification_settings, password_change, password_reset, profile_http,
    session_security, AuthState,
};
use axum::{
    routing::{get, post},
    Router,
};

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
            get(profile_http::page).post(profile_http::submit),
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
