//! A-06: one validated profile service for HTML and JSON.
use super::{session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use tor_accounts::{
    repositories::{
        profile::{Profile, ProfileError},
        PgAccounts,
    },
    services::profile::ProfileUpdate,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateForm {
    display_name: Option<String>,
    handle: Option<String>,
    adult_enabled: Option<bool>,
    expected_revision: i64,
    csrf_token: Option<String>,
}

impl From<UpdateForm> for ProfileUpdate {
    fn from(form: UpdateForm) -> Self {
        Self {
            display_name: form.display_name,
            handle: form.handle,
            adult_enabled: form.adult_enabled,
            expected_revision: form.expected_revision,
        }
    }
}

#[derive(Serialize)]
struct ProfileJson {
    id: String,
    display_name: String,
    handle: Option<String>,
    adult_enabled: bool,
    revision: i64,
    delivery_settings: String,
    csrf_token: String,
}

#[derive(Serialize)]
struct ErrorBody {
    error: ErrorJson,
}
#[derive(Serialize)]
struct ErrorJson {
    code: &'static str,
    message: &'static str,
    request_id: String,
}
pub(super) fn api_error(status: StatusCode, code: &'static str, message: &'static str) -> Response {
    private_response(
        (
            status,
            Json(ErrorBody {
                error: ErrorJson {
                    code,
                    message,
                    request_id: tor_accounts::services::security::generate_session_token(),
                },
            }),
        ),
        &[],
    )
}

async fn author_publication_settings(
    state: &AuthState,
    actor: i64,
    headers: &HeaderMap,
    csrf: &str,
) -> Result<String, StatusCode> {
    // Resolve the grant from A's live session, even on an HTML POST error.
    // Header presentation state is not a permission source.
    let token = state.cookies.session_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let Some((verified, _, administrator, can_create)) = state.accounts
        .active_session_header_with_permissions(&digest).await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    if verified != actor {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let permitted = administrator || can_create
        || state.authoring.count_owned_books(actor).await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)? > 0;
    if !permitted {
        return Ok(String::new());
    }
    let price = state
        .authoring
        .author_chapter_price_default(actor)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let template = state
        .authoring
        .author_delayed_publication_template(actor)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let volume = if state.checkout.batch_volume_discount_enabled() {
        Some(
            state
                .authoring
                .author_volume_discount(actor)
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?,
        )
    } else {
        None
    };
    let mut html = super::author_price_defaults::account_form(price, volume, csrf);
    html.push_str(
        &super::author_price_defaults::delayed_template::account_form(template.as_ref(), csrf),
    );
    let opening = state
        .authoring
        .author_paid_opening_form(actor)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    html.push_str(&super::author_opening_settings::account_form(opening, csrf));
    Ok(html)
}

async fn email_status(state: &AuthState, actor: i64, csrf: &str) -> String {
    let Ok(actor) = tor_contracts::auth::UserId::new(actor) else {
        return "<p>Статус электронной почты недоступен.</p>".to_owned();
    };
    match state.accounts.registration_email_state(actor).await {
        Ok(Some(status)) => super::email_confirmation::account_markup(
            status, super::email_confirmation::resend_available(state), csrf,
        ),
        _ => "<p>Статус электронной почты временно недоступен.</p>".to_owned(),
    }
}

pub(super) async fn page(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return private_response(status, &[]),
    };
    let profile = match state.accounts.profile(actor).await {
        Ok(Some(profile)) => profile,
        _ => return private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let publication = match author_publication_settings(&state, actor, &headers, &csrf).await {
        Ok(html) => html,
        Err(status) => return private_response(status, &[]),
    };
    let mut html = pages::profile_settings(&profile, &csrf, None, None);
    html.0 = html
        .0
        .replace("<!--AUTHOR_CHAPTER_PRICE_FORM-->", &publication)
        .replace("<!--PROFILE_EMAIL_STATUS-->", &email_status(&state, actor, &csrf).await);
    private_response(html, &cookies)
}

pub(super) async fn api_get(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => {
            return api_error(
                StatusCode::UNAUTHORIZED,
                "AUTH_REQUIRED",
                "Войдите в учётную запись",
            )
        }
        Err(status) => return api_error(status, "UNAVAILABLE", "Повторите позже"),
    };
    let profile = match state.accounts.profile(actor).await {
        Ok(Some(profile)) => profile,
        _ => {
            return api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "UNAVAILABLE",
                "Повторите позже",
            )
        }
    };
    let delivery = match state
        .notification_preferences
        .delivery_preference(actor)
        .await
    {
        Ok(mode) => mode.as_str().to_owned(),
        Err(_) => {
            return api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "UNAVAILABLE",
                "Повторите позже",
            )
        }
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(Json(profile_json(profile, delivery, csrf)), &cookies)
}

fn profile_json(p: Profile, delivery_settings: String, csrf_token: String) -> ProfileJson {
    ProfileJson {
        id: p.user_id.to_string(),
        display_name: p.display_name,
        handle: p.handle,
        adult_enabled: p.adult_enabled,
        revision: p.revision,
        delivery_settings,
        csrf_token,
    }
}

async fn save(
    accounts: &PgAccounts,
    actor: i64,
    mut update: ProfileUpdate,
) -> Result<i64, (StatusCode, &'static str, &'static str)> {
    update
        .validate()
        .map_err(|message| (StatusCode::UNPROCESSABLE_ENTITY, "INVALID_PROFILE", message))?;
    accounts
        .update_profile(actor, &update)
        .await
        .map_err(|error| match error {
            ProfileError::Stale => (
                StatusCode::CONFLICT,
                "STALE_REVISION",
                "Настройки уже изменились. Обновите страницу",
            ),
            ProfileError::Duplicate => (
                StatusCode::CONFLICT,
                "HANDLE_UNAVAILABLE",
                "Этот адрес профиля недоступен",
            ),
            ProfileError::HandleLocked => (
                StatusCode::CONFLICT,
                "HANDLE_LOCKED",
                "Логин уже закреплён. Бесплатно изменить или удалить его нельзя",
            ),
            ProfileError::PrivateEmail => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "PRIVATE_EMAIL",
                "Не используйте свою электронную почту в публичном имени",
            ),
            ProfileError::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "UNAVAILABLE",
                "Повторите позже",
            ),
        })
}

pub(super) async fn submit(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<UpdateForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return private_response(status, &[]),
    };
    let csrf = form.csrf_token.clone().unwrap_or_default();
    let update = ProfileUpdate::from(form);
    match save(&state.accounts, actor, update.clone()).await {
        Ok(_) => private_response(Redirect::to("/me/settings"), &[]),
        Err((status, _, message)) => match state.accounts.profile(actor).await {
            Ok(Some(profile)) => {
                let publication = match author_publication_settings(&state, actor, &headers, &csrf).await {
                    Ok(html) => html,
                    Err(status) => return private_response(status, &[]),
                };
                let mut html =
                    pages::profile_settings(&profile, &csrf, Some(message), Some(&update));
                html.0 = html
                    .0
                    .replace("<!--AUTHOR_CHAPTER_PRICE_FORM-->", &publication)
                    .replace("<!--PROFILE_EMAIL_STATUS-->", &email_status(&state, actor, &csrf).await);
                private_response((status, html), &[])
            }
            _ => private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
        },
    }
}

#[derive(Serialize)]
struct RevisionJson {
    revision: i64,
}
pub(super) async fn api_patch(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(form): Json<UpdateForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return api_error(
            StatusCode::FORBIDDEN,
            "CSRF_REQUIRED",
            "Обновите страницу настроек",
        );
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => {
            return api_error(
                StatusCode::UNAUTHORIZED,
                "AUTH_REQUIRED",
                "Войдите в учётную запись",
            )
        }
        Err(status) => return api_error(status, "UNAVAILABLE", "Повторите позже"),
    };
    match save(&state.accounts, actor, form.into()).await {
        Ok(revision) => private_response(Json(RevisionJson { revision }), &[]),
        Err((status, code, message)) => api_error(status, code, message),
    }
}
