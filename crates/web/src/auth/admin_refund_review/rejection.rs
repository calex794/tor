//! S036: explicit opt-in rejection of a buyer refund request.
//! A fresh password and session-bound one-use rejection proof are required.
//! Rejection mutates only the request state, never wallets, purchases or rights.
use super::super::{deny, AuthState};
use super::{
    navigation::{self, QueueKind},
    page_shell,
};
use axum::{
    extract::{rejection::FormRejection, Form, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use tor_accounts::services::security::{session_token_digest, verify_password_for_step_up};
use tor_commerce::repositories::refund_decisions::{
    rejection_step_up_payload_digest, DirectRefundRejectError, PgDirectRefundDecisions,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RejectionForm {
    request_id: String,
    expected_revision: String,
    reason: String,
    current_password: String,
    csrf_token: String,
    queue_return: Option<String>,
}

/// A denial is allowed even when no approved commercial refund policy exists;
/// it can never issue a credit or simulate payment settlement.
pub(super) fn enabled(state: &AuthState) -> bool {
    state.paid_checkout_enabled
        && std::env::var("TOR_ADMIN_SUPPORT_REFUNDS_ENABLED").as_deref() == Ok("1")
        && std::env::var("TOR_REFUND_REJECTION_HTTP_ENABLED").as_deref() == Ok("1")
}

#[cfg(test)]
fn form(request: i64, revision: i64, csrf: &str) -> String {
    form_with_return(request, revision, csrf, "")
}

pub(super) fn form_with_return(
    request: i64,
    revision: i64,
    csrf: &str,
    return_field: &str,
) -> String {
    format!(
        r#"<form class="admin-form ui-form-panel" method="post" action="/odmen/finance/refunds/reject" autocomplete="off">
           <h3>Отклонение заявки №{request}</h3>
           <input type="hidden" name="request_id" value="{request}">
           <input type="hidden" name="expected_revision" value="{revision}">
           <input type="hidden" name="csrf_token" value="{}">{return_field}
           <label>Причина отказа в возврате
             <textarea class="ui-textarea" name="reason" maxlength="1000" required></textarea>
           </label>
           <label>Подтверждение текущим паролем администратора
             <input class="ui-input" type="password" name="current_password"
                    autocomplete="current-password" required>
           </label>
           <p>Отказ в заявке не меняет баланс, покупку или право чтения.
           Сервер проверит роль, сессию, номер версии и одноразовое подтверждение.</p>
           <button class="ui-button" type="submit">Отклонить заявку</button></form>"#,
        crate::pages::escape_html(csrf)
    )
}

fn positive(raw: &str) -> Option<i64> {
    if raw.is_empty() || raw.len() > 19 || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    raw.parse::<i64>().ok().filter(|x| *x > 0)
}

fn fail(status: StatusCode, message: &'static str) -> Response {
    let mut response = page_shell(&format!(r#"<p role="alert">{message}</p>"#), &[]);
    *response.status_mut() = status;
    response
}

fn rejection_error(err: DirectRefundRejectError) -> (StatusCode, &'static str) {
    match err {
        DirectRefundRejectError::InvalidRequest => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Некорректный запрос. Обновите страницу и попробуйте снова.",
        ),
        DirectRefundRejectError::Forbidden => (
            StatusCode::FORBIDDEN,
            "Недостаточно полномочий для решения по заявке.",
        ),
        DirectRefundRejectError::StepUpRequired | DirectRefundRejectError::InvalidStepUp => (
            StatusCode::UNAUTHORIZED,
            "Повторное подтверждение личности не прошло.",
        ),
        DirectRefundRejectError::NotFound => (StatusCode::NOT_FOUND, "Заявка не найдена."),
        DirectRefundRejectError::RevisionConflict | DirectRefundRejectError::Conflict => (
            StatusCode::CONFLICT,
            "Решение не принято: состояние или версия заявки изменились.",
        ),
        DirectRefundRejectError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Проверка заявки временно недоступна.",
        ),
    }
}

pub(super) async fn submit(
    State(state): State<AuthState>,
    headers: HeaderMap,
    submitted: Result<Form<RejectionForm>, FormRejection>,
) -> Response {
    // Do not parse malformed form fields before the independent opt-in gate.
    if !enabled(&state) {
        return deny(StatusCode::NOT_FOUND);
    }
    let Some(session) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let session_digest = session_token_digest(&session);
    let verified = match state.accounts.session_actor(&session_digest).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !verified.administrator {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = verified.actor.user_id.get();
    let Ok(Form(form)) = submitted else {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let destination =
        match navigation::return_path(QueueKind::Refund, form.queue_return.as_deref()) {
            Ok(path) => path,
            Err(status) => return deny(status),
        };
    let (Some(request), Some(revision)) = (
        positive(&form.request_id),
        positive(&form.expected_revision),
    ) else {
        return fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Неверный идентификатор заявки.",
        );
    };
    let reason = form.reason.trim();
    if reason.is_empty()
        || reason.chars().count() > 1000
        || form.current_password.is_empty()
        || form.current_password.len() > 512
    {
        return fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Заполните причину и пароль.",
        );
    }
    // Same per-administrator attempt budget as approval; no second Argon2 queue.
    let attempt_key = session_token_digest(&format!("finance:refund:stepup:{actor}"));
    match state
        .accounts
        .permit_auth_attempt(&attempt_key, 6, 600)
        .await
    {
        Ok(true) => {}
        Ok(false) => return fail(StatusCode::TOO_MANY_REQUESTS, "Превышен лимит попыток."),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let password_hash = match state.accounts.password_hash_for_user(actor).await {
        Ok(Some(hash)) => hash,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let password = form.current_password;
    let verified = match state
        .password_jobs
        .run(move || verify_password_for_step_up(&password, &password_hash))
        .await
    {
        Ok(Some(proof)) => proof,
        Ok(None) => return fail(StatusCode::UNAUTHORIZED, "Пароль не подтверждён."),
        Err(status) => return deny(status),
    };
    let digest = rejection_step_up_payload_digest(actor, request, revision, reason);
    let proof_token = match state
        .accounts
        .issue_administrator_refund_rejection_step_up(
            actor,
            &session_digest,
            &verified,
            request,
            revision,
            &digest,
        )
        .await
    {
        Ok(token) => token,
        Err(tor_accounts::repositories::step_up::StepUpIssueError::Forbidden) => {
            return deny(StatusCode::FORBIDDEN);
        }
        Err(tor_accounts::repositories::step_up::StepUpIssueError::InvalidIntent) => {
            return deny(StatusCode::UNPROCESSABLE_ENTITY);
        }
        Err(tor_accounts::repositories::step_up::StepUpIssueError::StepUpRequired) => {
            return deny(StatusCode::UNAUTHORIZED);
        }
        Err(tor_accounts::repositories::step_up::StepUpIssueError::Unavailable) => {
            return deny(StatusCode::SERVICE_UNAVAILABLE);
        }
    };
    // No token is written to HTML, storage, logs or a client cookie.
    // Rejection consumes the one-use session proof in the same PostgreSQL
    // transaction that records the terminal decision without money movement.
    let result = PgDirectRefundDecisions::new(state.accounts.pool().clone())
        .reject_once(
            actor,
            &session_digest,
            &proof_token,
            request,
            revision,
            reason,
        )
        .await;
    match result {
        Ok(receipt) => {
            let destination = crate::pages::escape_html(&destination);
            let _ = state.accounts.clear_auth_attempt(&attempt_key).await;
            page_shell(
                &format!(
                    r#"<p role="status">Заявка №{} отклонена.
                       {}. Финансовые операции не выполнялись.</p>
                       <p><a href="{destination}">Вернуться</a></p>"#,
                    receipt.request_id,
                    if receipt.replayed {
                        "Повтор решения"
                    } else {
                        "Решение сохранено"
                    },
                ),
                &[],
            )
        }
        Err(err) => {
            let (status, message) = rejection_error(err);
            fail(status, message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s036_rejection_form_binds_request_revision_and_requires_password() {
        let markup = form(7, 3, "csrf");
        assert!(markup.contains("action=\"/odmen/finance/refunds/reject\""));
        assert!(markup.contains("name=\"current_password\""));
        assert!(markup.contains("name=\"request_id\" value=\"7\""));
        assert!(markup.contains("name=\"expected_revision\" value=\"3\""));
        assert!(!markup.contains("name=\"buyer_user_id\""));
        assert!(!markup.contains("name=\"amount_minor\""));
        assert!(positive("0").is_none());
        assert_eq!(positive("0008"), Some(8));
    }
}
