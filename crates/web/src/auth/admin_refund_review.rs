//! S036: audited administrator refund review and independently gated decisions.
//! A rejection records the terminal request state without moving money.
mod approval;
mod history;
pub(super) mod navigation;
mod prepare;
mod queue;
mod rejection;
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_commerce::repositories::admin_support_refunds::{
    PgSupportRefunds, RefundPurchase, RefundUserDetail, SupportRefundError,
};
use tor_commerce::repositories::refund_admin_review::{PgRefundAdminReview, RefundAdminViewError};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    before: Option<i64>,
    after: Option<i64>,
    q: Option<String>,
    status: Option<String>,
    purchase_id: Option<String>,
    tab: Option<String>,
    kind: Option<String>,
    user_id: Option<String>,
    history_before: Option<String>,
    history_after: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/odmen/finance/refunds", get(page))
        .route("/odmen/finance/refunds/user/{id}", get(buyer))
        .route(
            "/odmen/finance/refunds/prepare",
            post(prepare::submit).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/odmen/finance/refunds/approve",
            post(approval::submit).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/odmen/finance/refunds/reject",
            post(rejection::submit).layer(DefaultBodyLimit::max(4096)),
        )
}

fn page_shell(content: &str, cookies: &[String]) -> Response {
    let mut response = private_response(
        pages::layout(
            "Возвраты — администратор",
            "Административное рассмотрение конкретных покупок.",
            &pages::admin_shell::render(
                "/odmen/finance/refunds",
                &format!(
                    r#"<section class="me-page"><div class="container">
                    <header class="ui-page-header"><h1>Возвраты покупок</h1></header>
                    <p>Доступно только действующему администратору.
                    Выбирайте точный идентификатор покупки, а не произвольную сумму.
                    Внутренний возврат в кошелёк не является возвратом через банк
                    или платёжного провайдера.</p>
                    {content}<p><a href="/me">Кабинет</a></p>
                    </div></section>"#
                ),
            ),
        ),
        cookies,
    )
    .into_response();
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

fn response_error(err: SupportRefundError) -> Response {
    deny(match err {
        SupportRefundError::Invalid => StatusCode::BAD_REQUEST,
        SupportRefundError::Forbidden => StatusCode::FORBIDDEN,
        SupportRefundError::NotFound => StatusCode::NOT_FOUND,
        SupportRefundError::Conflict => StatusCode::CONFLICT,
        SupportRefundError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}

fn session_digest_from(state: &AuthState, headers: &HeaderMap) -> Result<[u8; 32], StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(session_token_digest(&token))
}

pub(super) async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<Cursor>,
) -> Response {
    if !matches!(session_user(&state, &headers).await, Ok(Some(_))) {
        return deny(StatusCode::UNAUTHORIZED);
    }
    let digest = match session_digest_from(&state, &headers) {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    match query.tab.as_deref() {
        Some("history") => {
            let filter = match history::Filter::parse(&query) {
                Ok(filter) => filter,
                Err(status) => return deny(status),
            };
            let page = match PgRefundAdminReview::new(state.accounts.pool().clone())
                .history(
                    &digest,
                    filter.kind,
                    filter.user_id,
                    filter.before,
                    filter.after,
                )
                .await
            {
                Ok(page) => page,
                Err(RefundAdminViewError::NotFound) => return deny(StatusCode::FORBIDDEN),
                Err(RefundAdminViewError::InvalidCursor) => return deny(StatusCode::BAD_REQUEST),
                Err(RefundAdminViewError::Unavailable) => {
                    return deny(StatusCode::SERVICE_UNAVAILABLE);
                }
            };
            return history::render(filter, page);
        }
        None if query.kind.is_none()
            && query.user_id.is_none()
            && query.history_before.is_none()
            && query.history_after.is_none() => {}
        _ => return deny(StatusCode::BAD_REQUEST),
    }
    let mut body = String::from(
        "<form method=\"get\" action=\"/odmen/finance/refunds\" class=\"admin-form ui-form-panel\">
         <label for=\"refund-user-search\">Пользователь: имя, @handle или ID</label>
         <input class=\"ui-input\" id=\"refund-user-search\" name=\"q\" maxlength=\"80\" required>
         <button class=\"ui-button\" type=\"submit\">Найти</button></form>
         <p><a href=\"/odmen/support\">Обращения в поддержку</a></p>",
    );
    if let Some(term) = query.q.as_deref() {
        match PgSupportRefunds::new(state.accounts.pool().clone())
            .search(&digest, term)
            .await
        {
            Ok(users) => {
                if users.is_empty() {
                    body.push_str(r#"<p class="admin-report-empty">Совпадений нет.</p>"#);
                } else {
                    body.push_str(r#"<h2>Результаты поиска</h2><p>До 12 совпадений. Выберите точного пользователя по имени и ID.</p>
                    <div class="admin-table-scroll" tabindex="0" role="region" aria-label="Результаты поиска покупателей">
                    <table class="admin-table--users"><thead><tr><th scope="col">Пользователь</th><th scope="col">Логин</th><th scope="col">ID</th></tr></thead><tbody>"#);
                    for user in users {
                        let handle = user.handle.as_deref().map_or_else(
                            || "Не задан".to_owned(),
                            |value| format!("@{}", pages::escape_html(value)),
                        );
                        write!(
                            body,
                            r#"<tr><td><a href="/odmen/finance/refunds/user/{}">{}</a></td><td>{}</td><td>{}</td></tr>"#,
                            user.id,
                            pages::escape_html(&user.name),
                            handle,
                            user.id
                        )
                        .expect("render user");
                    }
                    body.push_str("</tbody></table></div>");
                }
            }
            Err(error) => return response_error(error),
        }
    } else {
        let filter = match queue::Filter::parse(&query) {
            Ok(filter) => filter,
            Err(status) => return deny(status),
        };
        let page = match PgRefundAdminReview::new(state.accounts.pool().clone())
            .filtered(
                &digest,
                query.before,
                filter.state(),
                filter.purchase_id,
                query.after,
            )
            .await
        {
            Ok(page) => page,
            Err(RefundAdminViewError::NotFound) => return deny(StatusCode::FORBIDDEN),
            Err(RefundAdminViewError::InvalidCursor) => return deny(StatusCode::BAD_REQUEST),
            Err(RefundAdminViewError::Unavailable) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
        let (queue, cookies) = queue::render(&state, &headers, filter, page);
        body.push_str(&queue);
        return page_shell(&body, &cookies);
    }
    body.push_str(r#"<p><a href="/odmen/finance/refunds">К очереди возвратов</a></p>"#);
    page_shell(&body, &[])
}

pub(super) fn purchase_time_msk(acquired_utc: &str) -> String {
    let format = time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]");
    time::PrimitiveDateTime::parse(acquired_utc, &format)
        .ok()
        .and_then(|stamp| {
            stamp.assume_utc()
                .to_offset(time::macros::offset!(+3))
                .format(&format)
                .ok()
        })
        .map_or_else(
            || format!("{acquired_utc} UTC"),
            |local| format!("{local} МСК"),
        )
}

fn render_purchase(
    p: &RefundPurchase,
    buyer_id: i64,
    support: Option<i64>,
    csrf: &str,
    enabled: bool,
    rejection_enabled: bool,
    return_field: &str,
) -> String {
    let mut body = format!(
        "<article class=\"admin-record\"><h2>{} / {}</h2>
         <div class=\"admin-record__meta\"><p><code>Покупка №{}</code> · {}</p>
         <p>Стоимость: {} PC</p>
         <p>Доступ к главе: {} · Возврат/отзыв: {}</p></div>",
        pages::escape_html(&p.book),
        pages::escape_html(&p.chapter),
        p.id,
        pages::escape_html(&purchase_time_msk(&p.acquired)),
        crate::pc_amount::amount(p.amount_minor),
        if p.first_exposed {
            "выдавался"
        } else {
            "ещё не выдавался"
        },
        if p.revoked { "да" } else { "нет" },
    );
    if let Some(position) = p.batch_position {
        write!(
            body,
            "<p>Позиция {} в пакетной покупке (можно вернуть отдельно).</p>",
            position
        )
        .expect("batch label");
    }
    if let Some(status) = &p.request_state {
        let label = match status.as_str() {
            "pending" => "Ожидает решения",
            "approved" => "Одобрен",
            "rejected" => "Отклонён",
            _ => "Неизвестное состояние",
        };
        write!(body, "<p>Последний запрос: {label}</p>").expect("refund state");
    }
    if enabled && !p.revoked {
        match (
            p.request_id,
            p.request_state.as_deref(),
            p.request_revision,
            p.support_intent,
        ) {
            (Some(request), Some("pending"), Some(revision), true) => {
                body.push_str(&approval::support_form_with_return(
                    request, revision, csrf, return_field,
                ));
            }
            (None, _, _, _) | (_, Some("rejected"), _, _) => {
                if let Some(conversation) = support {
                    write!(
                        body,
                        "<details><summary>Подготовить возврат</summary>
                         <form class=\"admin-form\" method=\"post\" action=\"/odmen/finance/refunds/prepare\" autocomplete=\"off\">
                         <input type=\"hidden\" name=\"buyer_id\" value=\"{}\">
                         <input type=\"hidden\" name=\"purchase_id\" value=\"{}\">
                         <input type=\"hidden\" name=\"conversation_id\" value=\"{}\">
                         <input type=\"hidden\" name=\"command_key\" value=\"{}\">
                         <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">{return_field}
                         <label>Основание исключительного возврата через поддержку
                           <textarea class=\"ui-textarea\" name=\"reason\" maxlength=\"1000\" required></textarea>
                         </label>
                         <button class=\"ui-button\" type=\"submit\">Подготовить возврат этой покупки</button></form></details>",
                        buyer_id, p.id, conversation,
                        tor_accounts::services::security::generate_session_token(),
                        pages::escape_html(csrf),
                    ).expect("support refund form");
                }
            }
            _ => {}
        }
    }
    if let (true, false, Some("pending"), Some(request), Some(revision)) = (
        rejection_enabled,
        p.revoked,
        p.request_state.as_deref(),
        p.request_id,
        p.request_revision,
    ) {
        body.push_str(&rejection::form_with_return(
            request, revision, csrf, return_field,
        ));
    }
    body.push_str("</article>");
    body
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BuyerCursor {
    before: Option<i64>,
}

pub(super) async fn buyer(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(user_id): Path<i64>,
    Query(cursor): Query<BuyerCursor>,
) -> Response {
    if !matches!(session_user(&state, &headers).await, Ok(Some(_))) {
        return deny(StatusCode::UNAUTHORIZED);
    }
    let digest = match session_digest_from(&state, &headers) {
        Ok(digest) => digest,
        Err(status) => return deny(status),
    };
    let detail = match PgSupportRefunds::new(state.accounts.pool().clone())
        .user_purchases(&digest, user_id, cursor.before)
        .await
    {
        Ok(Some(detail)) => detail,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(err) => return response_error(err),
    };
    let enabled = approval::enabled(&state);
    let rejection_enabled = rejection::enabled(&state);
    let (csrf, cookies) = if enabled || rejection_enabled {
        state.cookies.csrf_for_page(&headers)
    } else {
        (String::new(), Vec::new())
    };
    let mut body = format!(
        "<h2>Профиль: {} · ID {}</h2><p>Имя пользователя: @{}</p>
         <p><a href=\"/odmen/finance/refunds\">Вернуться к поиску</a></p>",
        pages::escape_html(&detail.user.name),
        detail.user.id,
        pages::escape_html(detail.user.handle.as_deref().unwrap_or("не задано")),
    );
    body.push_str(&account_purchase_cards(
        &state,
        &detail,
        &csrf,
        &format!("/odmen/finance/refunds/user/{user_id}?before="),
        &navigation::buyer_token(user_id, cursor.before),
    ));
    page_shell(&body, &cookies)
}

/// Shared purchase presentation. Both callers obtain the detail through the
/// audited exact-buyer repository; all decision forms retain their old gates.
pub(super) fn account_purchase_cards(
    state: &AuthState,
    detail: &RefundUserDetail,
    csrf: &str,
    next_prefix: &str,
    return_token: &str,
) -> String {
    let return_field = navigation::return_field(return_token);
    let enabled = approval::enabled(state);
    let rejection_enabled = rejection::enabled(state);
    let mut body = String::new();
    if let Some(case_id) = detail.support_conversation_id {
        write!(
            body,
            "<p><a href=\"/odmen/support/{}\">Обращение в поддержку №{}</a></p>",
            case_id, case_id
        )
        .expect("case link");
    } else {
        body.push_str(
            "<p>Нет подтверждённого обращения: подготовка исключительного возврата недоступна.</p>",
        );
    }
    if detail.purchases.is_empty() {
        body.push_str(r#"<p class="admin-report-empty">Покупок глав нет.</p>"#);
    }
    let next = detail.purchases.last().map(|p| p.id);
    let count = detail.purchases.len();
    for purchase in &detail.purchases {
        body.push_str(&render_purchase(
            purchase,
            detail.user.id,
            detail.support_conversation_id,
            csrf,
            enabled,
            rejection_enabled,
            &return_field,
        ));
    }
    if count == 30
        && let Some(last) = next
    {
        let path = pages::escape_html(&format!("{next_prefix}{last}"));
        write!(
            body,
            r#"<p class="admin-report-pagination"><a href="{path}">Следующие покупки</a></p>"#
        )
        .expect("purchase cursor");
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purchase_time_uses_moscow_date_and_explicit_fallback() {
        assert_eq!(purchase_time_msk("2026-12-31 22:30"), "2027-01-01 01:30 МСК");
        assert_eq!(purchase_time_msk("invalid"), "invalid UTC");
    }

    #[test]
    fn s036_admin_purchase_cards_escape_title_and_bind_to_exact_purchase() {
        let row = RefundPurchase {
            id: 9,
            book: "<img src=x>".to_owned(),
            chapter: "<script>alert(1)</script>".to_owned(),
            amount_minor: 300,
            acquired: "2026-11-10 00:00".to_owned(),
            batch_position: Some(2),
            first_exposed: true,
            revoked: false,
            request_id: None,
            request_state: None,
            request_revision: None,
            support_intent: false,
        };
        let return_field = navigation::return_field("buyer:12:8");
        let html = render_purchase(&row, 12, Some(7), "csrf", true, false, &return_field);
        assert!(html.contains(r#"name="queue_return" value="buyer:12:8""#));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("&lt;img src=x&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("name=\"purchase_id\" value=\"9\""));
        assert!(html.contains("name=\"buyer_id\" value=\"12\""));
        assert!(html.contains("name=\"conversation_id\" value=\"7\""));
        assert!(!html.contains("name=\"amount_minor\""));
        assert!(html.contains("Позиция 2"));
        assert!(html.contains("action=\"/odmen/finance/refunds/prepare\""));
        let mut pending = row;
        pending.request_id = Some(31);
        pending.request_revision = Some(1);
        pending.request_state = Some("pending".into());
        let off = render_purchase(&pending, 12, Some(7), "csrf", true, false, &return_field);
        assert!(!off.contains("/odmen/finance/refunds/reject"));
        let on = render_purchase(&pending, 12, Some(7), "csrf", true, true, &return_field);
        assert!(on.contains("/odmen/finance/refunds/reject"));
        pending.request_state = Some("rejected".into());
        assert!(!render_purchase(&pending, 12, Some(7), "csrf", true, true, &return_field)
            .contains("/odmen/finance/refunds/reject"));
    }
}
