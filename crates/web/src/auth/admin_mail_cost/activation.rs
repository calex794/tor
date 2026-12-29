//! Explicit two-step activation. Review never enables mail.
use super::{operator, pages, profile, valid_csrf, AuthState};
use crate::{
    auth_cookies::{deny, private_response},
    flow_runtime::mail::MailControl,
};
use axum::{
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    Extension,
};
use serde::Deserialize;
use tor_accounts::{
    repositories::step_up::StepUpIssueError,
    services::security::{session_token_digest, verify_password_for_step_up},
};
use tor_mail::{
    domain::{launch::LaunchSnapshot, postbox_profile::SealedProfile, MailOutcome},
    repositories::launch::PgMailLaunch,
    services::{
        launch::{LaunchError, LaunchScope},
        operator_test::OperatorTestResult,
    },
};
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewForm {
    csrf_token: String,
    revision: i64,
    mode: ActivationMode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConfirmForm {
    csrf_token: String,
    challenge: String,
    evidence_sha256: String,
    reviewed: String,
    current_password: String,
    mode: ActivationMode,
    delivery_code: Option<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ActivationMode {
    Dispatch,
    OperatorTest,
}

async fn scope_for(
    launch: &PgMailLaunch,
    control: &MailControl,
    digest: &[u8; 32],
    mode: ActivationMode,
) -> Result<LaunchScope, StatusCode> {
    match mode {
        ActivationMode::Dispatch => Ok(LaunchScope::Dispatch),
        ActivationMode::OperatorTest => {
            let recipient = control
                .test_recipient()
                .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
            let actor = launch
                .admin_test_actor(digest, recipient)
                .await
                .map_err(profile::status)?;
            Ok(LaunchScope::OperatorTest(actor))
        }
    }
}

fn decode32(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 {
        return None;
    }
    let mut bytes = [0; 32];
    hex::decode_to_slice(value, &mut bytes).ok()?;
    (bytes != [0; 32]).then_some(bytes)
}

fn launch_status(error: LaunchError) -> StatusCode {
    match error {
        LaunchError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::CONFLICT,
    }
}

pub(super) fn entry(csrf: &str, revision: i64, test_available: bool) -> String {
    let csrf = pages::escape_html(csrf);
    let test = if test_available {
        "<button type=\"submit\" name=\"mode\" value=\"operator_test\">Подготовить тестовое письмо</button>"
    } else {
        ""
    };
    format!(
        "<section class=\"section\"><div class=\"container\"><h2>Активация отправки</h2>\
         <form method=\"post\" action=\"/odmen/system-mail/activation/review\">\
         <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\">\
         <input type=\"hidden\" name=\"revision\" value=\"{revision}\">\
         <button type=\"submit\" name=\"mode\" value=\"dispatch\">Подготовить рабочую отправку</button>{test}</form></div></section>"
    )
}

fn review_body(
    snapshot: &LaunchSnapshot,
    candidate: &SealedProfile,
    challenge: &[u8; 32],
    csrf: &str,
    scope: LaunchScope,
    test_recipient: Option<&str>,
) -> Option<String> {
    let (mode, explanation, button) = match scope {
        LaunchScope::Dispatch => (
            "dispatch",
            "Для рабочей отправки нужен код из последнего полученного тестового письма и новая сверка расходов после теста.".to_owned(),
            "Проверить SMTP и включить отправку",
        ),
        LaunchScope::OperatorTest(_) => (
            "operator_test",
            format!(
                "Будет разрешена одна тестовая отправка на {}. Обычная очередь не включится. После теста остановите допуск и выполните сверку расходов.",
                pages::escape_html(test_recipient?),
            ),
            "Проверить SMTP и отправить тестовое письмо",
        ),
    };
    let delivery = if scope == LaunchScope::Dispatch {
        "<label>Код из полученного тестового письма <input class=\"ui-input\" name=\"delivery_code\" minlength=\"64\" maxlength=\"64\" required autocomplete=\"off\"></label>"
    } else {
        ""
    };
    let cost = snapshot.review_cost();
    let usage = cost.usage?;
    let limits = cost.limits;
    let estimate = usage.estimate_kopecks(0)?;
    let csrf = pages::escape_html(csrf);
    let month = pages::escape_html(snapshot.month());
    let sender = pages::escape_html(candidate.identity().sender());
    let identity = pages::escape_html(candidate.identity().identity_id());
    let evidence = hex::encode(snapshot.evidence());
    let challenge = hex::encode(challenge);
    Some(format!(
        "<section class=\"book-section-card\"><h1>Подтверждение активации</h1>\
         <p>Профиль {identity}, отправитель {sender}. Месяц {month} (МСК).</p>\
         <p>Ревизия политики: {}. Попыток: {}. Бесплатная квота: {}.\
         Базовые расходы: {}. Тариф за 1000: {}. Оценка: {}. Бюджет: {}.</p>\
         <p>Пороги: {}, {}, {}. SHA-256 сверки: <code>{evidence}</code>.</p>\
         <p>Независимо проверьте документ сверки и профиль. Подтверждение действует пять минут.\
         {explanation}</p>\
         <form class=\"admin-form\" method=\"post\" action=\"/odmen/system-mail/activation/confirm\" autocomplete=\"off\">\
         <input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\">\
         <input type=\"hidden\" name=\"challenge\" value=\"{challenge}\">\
         <input type=\"hidden\" name=\"mode\" value=\"{mode}\">\
         <label>SHA-256 проверенного документа <input class=\"ui-input\" name=\"evidence_sha256\" minlength=\"64\" maxlength=\"64\" required></label>\
         <label><span><input type=\"checkbox\" name=\"reviewed\" value=\"yes\" required> Я проверил профиль, расходы и разрешаю отправку</span></label>\
         {delivery}\
         <label>Текущий пароль <input class=\"ui-input\" type=\"password\" name=\"current_password\" maxlength=\"512\" autocomplete=\"current-password\" required></label>\
         <button class=\"ui-button\" type=\"submit\">{button}</button></form>\
         <p><a href=\"/odmen/system-mail\">Вернуться к системной почте</a></p></section>",
        snapshot.policy_revision(),
        usage.reserved_attempts,
        usage.free_allowance,
        super::view::money(usage.baseline_kopecks),
        super::view::money(usage.rate_per_thousand),
        super::view::money(estimate),
        super::view::money(limits.monthly_limit),
        super::view::money(limits.warning_1),
        super::view::money(limits.warning_2),
        super::view::money(limits.news_pause),
    ))
}

pub(super) async fn review(
    State(state): State<AuthState>,
    headers: HeaderMap,
    control: Option<Extension<MailControl>>,
    Form(form): Form<ReviewForm>,
) -> Response {
    let digest = match operator(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return deny(error),
    };
    if !valid_csrf(&state, &headers, &form.csrf_token) || !profile::secure_origin(&state) {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(Extension(control)) = control else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let launch = PgMailLaunch::new(state.accounts.pool().clone());
    let (snapshot, candidate) = match launch.admin_review_candidate(&digest).await {
        Ok(value) => value,
        Err(error) => return deny(profile::status(error)),
    };
    if snapshot.policy_revision() != form.revision {
        return deny(StatusCode::CONFLICT);
    }
    let scope = match scope_for(&launch, &control, &digest, form.mode).await {
        Ok(value) => value,
        Err(error) => return deny(error),
    };
    let challenge = match control.fence().begin_review(&snapshot, scope, digest) {
        Ok(value) => value,
        Err(error) => return deny(launch_status(error)),
    };
    let Some(body) = review_body(
        &snapshot,
        &candidate,
        &challenge,
        &form.csrf_token,
        scope,
        control.test_recipient(),
    ) else {
        return deny(StatusCode::CONFLICT);
    };
    let content = pages::admin_shell::render("/odmen/system-mail", &body);
    let page = crate::header_nav::with_verified_post_header(|| {
        pages::layout("Активация почты", "Подтверждение параметров", &content)
    });
    private_response(page, &[])
}

pub(super) async fn confirm(
    State(state): State<AuthState>,
    headers: HeaderMap,
    control: Option<Extension<MailControl>>,
    Form(form): Form<ConfirmForm>,
) -> Response {
    let password = Zeroizing::new(form.current_password);
    let delivery_code = form.delivery_code.map(Zeroizing::new);
    let digest = match operator(&state, &headers).await {
        Ok(value) => value,
        Err(error) => return deny(error),
    };
    if !valid_csrf(&state, &headers, &form.csrf_token) || !profile::secure_origin(&state) {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(Extension(control)) = control else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let (Some(challenge), Some(evidence)) =
        (decode32(&form.challenge), decode32(&form.evidence_sha256))
    else {
        return deny(StatusCode::BAD_REQUEST);
    };
    if form.reviewed != "yes" {
        return deny(StatusCode::BAD_REQUEST);
    }
    let launch = PgMailLaunch::new(state.accounts.pool().clone());
    let (snapshot, candidate) = match launch.admin_review_candidate(&digest).await {
        Ok(value) => value,
        Err(error) => return deny(profile::status(error)),
    };
    let scope = match scope_for(&launch, &control, &digest, form.mode).await {
        Ok(value) => value,
        Err(error) => return deny(error),
    };
    if let Err(error) = control
        .fence()
        .precheck_review(&challenge, &digest, &snapshot, scope, &evidence)
    {
        return deny(launch_status(error));
    }
    let delivery = match (scope, delivery_code.as_ref()) {
        (LaunchScope::Dispatch, Some(code)) => {
            let Some(proof) = control.delivery_proof(code.as_str()) else {
                return deny(StatusCode::SERVICE_UNAVAILABLE);
            };
            if let Err(error) = launch
                .admin_check_dispatch_delivery(&digest, &snapshot, proof)
                .await
            {
                return deny(profile::status(error));
            }
            Some(proof)
        }
        (LaunchScope::OperatorTest(_), None) => None,
        _ => return deny(StatusCode::CONFLICT),
    };
    let actor = match state.accounts.session_actor(&digest).await {
        Ok(Some(value)) if value.administrator => value.actor.user_id.get(),
        Ok(_) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if password.is_empty() || password.len() > 512 {
        return deny(StatusCode::UNAUTHORIZED);
    }
    let attempt_key = session_token_digest(&format!("auth:mail-activation-stepup:{actor}"));
    match state
        .accounts
        .permit_auth_attempt(&attempt_key, 6, 600)
        .await
    {
        Ok(true) => {}
        Ok(false) => return deny(StatusCode::TOO_MANY_REQUESTS),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let hash = match state.accounts.password_hash_for_user(actor).await {
        Ok(Some(hash)) => Zeroizing::new(hash),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let verified = match state
        .password_jobs
        .run(move || verify_password_for_step_up(&password, &hash))
        .await
    {
        Ok(Some(value)) => value,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    let probe_key = session_token_digest(&format!("mail:postbox-probe:{actor}"));
    match state.accounts.permit_auth_attempt(&probe_key, 3, 60).await {
        Ok(true) => {}
        Ok(false) => return deny(StatusCode::TOO_MANY_REQUESTS),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let master = match profile::master_key() {
        Ok(value) => value,
        Err(error) => return deny(error),
    };
    if let Err(error) = profile::probe_candidate(&master, &candidate).await {
        return deny(error);
    }
    let (fresh, fresh_candidate) = match launch.admin_review_candidate(&digest).await {
        Ok(value) => value,
        Err(error) => return deny(profile::status(error)),
    };
    if fresh != snapshot || fresh_candidate.intent_digest() != candidate.intent_digest() {
        return deny(StatusCode::CONFLICT);
    }
    match scope_for(&launch, &control, &digest, form.mode).await {
        Ok(value) if value == scope => {}
        Ok(_) => return deny(StatusCode::CONFLICT),
        Err(error) => return deny(error),
    }
    let intent = match control.fence().confirm_review(
        &challenge,
        &digest,
        &fresh,
        &evidence,
        &candidate.intent_digest(),
    ) {
        Ok(value) => value,
        Err(error) => return deny(launch_status(error)),
    };
    let proof = match state
        .accounts
        .issue_administrator_mail_activation_step_up(
            actor,
            &digest,
            &verified,
            intent.policy_revision(),
            &intent.proof_digest(),
        )
        .await
    {
        Ok(value) => Zeroizing::new(value),
        Err(StepUpIssueError::Forbidden) => return deny(StatusCode::NOT_FOUND),
        Err(StepUpIssueError::StepUpRequired) => return deny(StatusCode::UNAUTHORIZED),
        Err(StepUpIssueError::InvalidIntent) => return deny(StatusCode::BAD_REQUEST),
        Err(StepUpIssueError::Unavailable) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if let Err(error) = launch
        .admin_activate_with_delivery(&digest, &proof, &intent, delivery)
        .await
    {
        return deny(profile::status(error));
    }
    // A DB commit alone cannot arm sending. Never automatically roll back
    // an ambiguous commit: another operator could own a newer revision.
    let active = match launch.snapshot().await {
        Ok(Some(value)) => value,
        _ => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if let Err(error) = control.fence().complete_activation(intent, &active) {
        return deny(launch_status(error));
    }
    let _ = state.accounts.clear_auth_attempt(&attempt_key).await;
    match scope {
        LaunchScope::Dispatch => private_response(Redirect::to("/odmen/system-mail"), &[]),
        LaunchScope::OperatorTest(actor) => {
            let result = control.run_operator_test(&active, actor, &digest).await;
            test_result(result)
        }
    }
}

fn test_result(result: OperatorTestResult) -> Response {
    let message = match result {
        OperatorTestResult::Terminal(MailOutcome::Accepted) => "SMTP принял письмо. Это не доказательство доставки во входящие.",
        OperatorTestResult::Terminal(MailOutcome::Failed) => "SMTP отклонил письмо. Повторной отправки не будет.",
        OperatorTestResult::Terminal(MailOutcome::Uncertain) => "Результат SMTP неопределён. Повторной отправки не будет.",
        OperatorTestResult::Terminal(MailOutcome::Cancelled) | OperatorTestResult::NotSent => "Отправка не началась или была отменена. Резерв расходов мог сохраниться.",
        OperatorTestResult::Unavailable => "Результат не подтверждён. Письмо могло быть принято, расходы могли быть учтены. Не повторяйте автоматически.",
    };
    let body = format!(
        "<section class=\"book-section-card\"><h1>Тестовое письмо</h1><p role=\"status\">{message}</p>\
         <p>Обычная очередь не включалась. Проверьте результат у провайдера, остановите бюджетный допуск и выполните сверку перед новой активацией.</p>\
         <p><a href=\"/odmen/system-mail\">Вернуться к системной почте</a></p></section>"
    );
    let content = pages::admin_shell::render("/odmen/system-mail", &body);
    let page = crate::header_nav::with_verified_post_header(|| {
        pages::layout("Тестовое письмо", "Результат попытки", &content)
    });
    private_response(page, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activation_input_is_bounded_and_entry_does_not_confirm() {
        assert_eq!(decode32(&"ab".repeat(32)), Some([0xab; 32]));
        assert!(decode32(&"00".repeat(32)).is_none());
        assert!(decode32(&"ab".repeat(33)).is_none());
        assert!(decode32(&"gg".repeat(32)).is_none());
        let html = entry("<fixture>", 17, false);
        assert!(html.contains("&lt;fixture&gt;"));
        assert!(html.contains("/activation/review"));
        assert!(!html.contains("/activation/confirm"));
        assert!(!html.contains("value=\"operator_test\""));
        assert!(html.contains("value=\"dispatch\""));
        let test = entry("<fixture>", 17, true);
        assert!(test.contains("value=\"operator_test\""));
        assert!(!test.contains("name=\"recipient\""));
    }
}
