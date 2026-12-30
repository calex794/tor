//! S038: actor-scoped creator-finance statement and guarded pending intent.
//! No reader-wallet cash-out, bank details, or external payout are implemented.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{DefaultBodyLimit, Form, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Html, Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::fmt::Write;
use tor_commerce::{
    domain::money::IdempotencyKey,
    repositories::creator_finance::{
        CreatorEarningLine, CreatorFinanceError, CreatorFinanceTotals, CreatorPayoutRequest,
        CreatorRefundLine, PgCreatorFinance,
    },
};

#[derive(Deserialize, Default)]
struct FinanceQuery {
    tab: Option<String>,
    number: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FinanceTab {
    Stats,
    Refunds,
    Payouts,
}

impl FinanceQuery {
    fn number(&self) -> Result<Option<i64>, StatusCode> {
        let input = self.number.as_deref().map(str::trim);
        let Some(raw) = input.filter(|v| !v.is_empty()) else {
            return Ok(None);
        };
        if raw.len() > 19 || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(StatusCode::BAD_REQUEST);
        }
        let number = raw.parse::<i64>().map_err(|_| StatusCode::BAD_REQUEST)?;
        if number <= 0 {
            return Err(StatusCode::BAD_REQUEST);
        }
        Ok(Some(number))
    }
}

impl FinanceTab {
    fn parse(tab: Option<&str>) -> Self {
        match tab {
            Some("refunds") => Self::Refunds,
            Some("payouts") => Self::Payouts,
            _ => Self::Stats,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestForm {
    csrf_token: String,
    intent_key: String,
    amount_rub: Option<String>,
    amount_pc: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route(
        "/me/finance",
        get(page).post(submit).layer(DefaultBodyLimit::max(4096)),
    )
}

/// Requires an explicit operator opt-in. Default production and CI is OFF.
/// A pending request is not payment authorization or external settlement.
fn reservations_enabled() -> bool {
    std::env::var("TOR_CREATOR_PAYOUT_REQUESTS_ENABLED").as_deref() == Ok("1")
}

fn pc(minor: i64) -> String {
    format!("{} PC", crate::pc_amount::amount(minor))
}

fn reserve_minor(input: &str) -> Option<i64> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 16 {
        return None;
    }
    let whole = trimmed.split(['.', ',']).next().unwrap_or("");
    if whole.len() > 12 {
        return None;
    }
    let minor = crate::pc_amount::parse_pc(trimmed).ok()?;
    (1..=1_000_000_000_000).contains(&minor).then_some(minor)
}

fn submitted_reserve(legacy: Option<&str>, pc: Option<&str>) -> Option<i64> {
    match (legacy, pc) {
        (Some(value), None) | (None, Some(value)) => reserve_minor(value),
        _ => None,
    }
}

fn noindex(mut response: Response) -> Response {
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow, noarchive"),
    );
    response
}

mod statement;

fn render(
    totals: &CreatorFinanceTotals,
    earnings: &[CreatorEarningLine],
    refunds: &[CreatorRefundLine],
    history: &[CreatorPayoutRequest],
    csrf: &str,
    allow_requests: bool,
    selection: (FinanceTab, Option<i64>),
) -> Html<String> {
    let (tab, number) = selection;
    let matched = |id: i64| number.is_none_or(|value| value == id);
    let no_match =
        "<li class=\"review-queue__empty\">В последних операциях такого номера нет.</li>";
    let mut rows = String::new();
    for row in history.iter().filter(|row| matched(row.id)) {
        let state = match row.state.as_str() {
            "pending" => "Ожидает решения — деньги не перечислены",
            "rejected" => "Отклонена — резерв освобождён",
            "posted" => "Внутренняя проводка создана — банковский перевод не подтверждён",
            _ => "Статус не подтверждён",
        };
        write!(
            rows,
            "<li class=\"book-section-card\">Заявка №{} от {} UTC: {} — {state}</li>",
            row.id,
            pages::escape_html(&row.created_utc),
            pc(row.amount_minor)
        )
        .expect("bounded history");
    }
    if rows.is_empty() {
        rows.push_str(if number.is_some() {
            no_match
        } else {
            "<li class=\"review-queue__empty\">Заявок пока нет.</li>"
        });
    }
    // In NEwBOO the finance area has three tabs. Render only the actor-bound,
    // bounded read model selected by the visitor. Neither a book title nor
    // another user's share or any buyer identity is projected.
    let mut details = String::new();
    match tab {
        FinanceTab::Stats => {
            let form = statement::reservation(totals, csrf, allow_requests);
            write!(
                details,
                "<section class=\"book-section-card\" aria-label=\"Резервирование\">\
                 <h2>Резервирование</h2>{form}</section>"
            )
            .expect("String");
            details.push_str(
                "<section class=\"finance-history\"><h2 class=\"ui-section-header__title\">Последние начисления</h2><ul class=\"me-block-grid\">",
            );
            let mut found = false;
            for line in earnings.iter().filter(|line| matched(line.purchase_id)) {
                found = true;
                let status = match line.status.as_str() {
                    "mature" => "Созрело",
                    "immature" => "Удержание до созревания",
                    "refund_hold" => "Ожидается решение по возврату",
                    "reversed" => "Подтверждён возврат",
                    "swapped" => "Начисление отменено обменом главы",
                    _ => "Статус не подтверждён",
                };
                write!(
                    details,
                    "<li class=\"book-section-card\">Покупка №{} · доля {}% · начислено {} · возвращено {} \
                     · {} UTC · {status}</li>",
                    line.purchase_id,
                    line.share_percent,
                    pc(line.amount_minor),
                    pc(line.reversed_minor),
                    pages::escape_html(&line.earned_utc),
                )
                .expect("bounded earning rows");
            }
            if !found {
                details.push_str(if number.is_some() {
                    no_match
                } else {
                    "<li class=\"review-queue__empty\">Подтверждённых начислений пока нет.</li>"
                });
            }
            details.push_str(
                "</ul><p class=\"ui-section-header__text\">Показаны последние 50 начислений.</p></section>",
            );
        }
        FinanceTab::Refunds => {
            details.push_str(
                "<section class=\"finance-history\"><h2 class=\"ui-section-header__title\">Возвраты авторских начислений</h2><ul class=\"me-block-grid\">",
            );
            let mut found = false;
            for line in refunds.iter().filter(|line| matched(line.purchase_id)) {
                found = true;
                write!(
                    details,
                    "<li class=\"book-section-card\">Покупка №{} · удержано {} · {} UTC</li>",
                    line.purchase_id,
                    pc(line.amount_minor),
                    pages::escape_html(&line.reversed_utc)
                )
                .expect("bounded refund rows");
            }
            if !found {
                details.push_str(if number.is_some() {
                    no_match
                } else {
                    "<li class=\"review-queue__empty\">Подтверждённых возвратов пока нет.</li>"
                });
            }
            details.push_str(
                "</ul><p class=\"ui-section-header__text\">Показаны последние 50 возвратов.</p></section>",
            );
        }
        FinanceTab::Payouts => {
            write!(
                details,
                "<section class=\"finance-history\"><h2 class=\"ui-section-header__title\">История заявок на резерв</h2><ul class=\"me-block-grid\">{rows}</ul>\
                 <p class=\"ui-section-header__text\">Показаны последние 30 заявок. Банковский перевод требует отдельного подтверждения.</p></section>"
            )
            .expect("String");
        }
    }
    statement::page(totals, csrf, tab, number, &details)
}

fn request_error(error: CreatorFinanceError) -> StatusCode {
    match error {
        CreatorFinanceError::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
        CreatorFinanceError::Forbidden => StatusCode::FORBIDDEN,
        CreatorFinanceError::Conflict => StatusCode::CONFLICT,
        CreatorFinanceError::Insufficient => StatusCode::CONFLICT,
        CreatorFinanceError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        CreatorFinanceError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<FinanceQuery>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(id)) => id,
        Ok(None) => return noindex(private_response(Redirect::to("/login"), &[])),
        Err(status) => return deny(status),
    };
    let number = match query.number() {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    let repo = PgCreatorFinance::new(state.accounts.pool().clone());
    let totals = match repo.totals(actor).await {
        Ok(totals) => totals,
        Err(e) => return deny(request_error(e)),
    };
    let tab = FinanceTab::parse(query.tab.as_deref());
    let earnings = if tab == FinanceTab::Stats {
        match repo.recent_earnings(actor).await {
            Ok(rows) => rows,
            Err(e) => return deny(request_error(e)),
        }
    } else {
        Vec::new()
    };
    let refunds = if tab == FinanceTab::Refunds {
        match repo.recent_refunds(actor).await {
            Ok(rows) => rows,
            Err(e) => return deny(request_error(e)),
        }
    } else {
        Vec::new()
    };
    let history = if tab == FinanceTab::Payouts {
        match repo.history(actor).await {
            Ok(rows) => rows,
            Err(e) => return deny(request_error(e)),
        }
    } else {
        Vec::new()
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    noindex(private_response(
        render(
            &totals,
            &earnings,
            &refunds,
            &history,
            &csrf,
            reservations_enabled(),
            (tab, number),
        ),
        &cookies,
    ))
}

async fn submit(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<RequestForm>,
) -> Response {
    if !reservations_enabled() {
        return deny(StatusCode::NOT_FOUND);
    }
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(id)) => id,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let Some(amount_minor) =
        submitted_reserve(form.amount_rub.as_deref(), form.amount_pc.as_deref())
    else {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    };
    let Ok(key) = IdempotencyKey::parse(&form.intent_key) else {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    };
    match PgCreatorFinance::new(state.accounts.pool().clone())
        .reserve_once(actor, amount_minor, &key)
        .await
    {
        Ok(_) => noindex(private_response(Redirect::to("/me/finance"), &[])),
        Err(error) => deny(request_error(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        render, reserve_minor, submitted_reserve, CreatorEarningLine, CreatorFinanceTotals,
        CreatorPayoutRequest, CreatorRefundLine, FinanceTab,
    };

    #[test]
    fn statement_rejects_bad_numbers_and_keeps_empty_search() {
        let parse = |value: &str| {
            super::FinanceQuery {
                tab: None,
                number: Some(value.to_owned()),
            }
            .number()
        };
        assert_eq!(parse(""), Ok(None));
        assert_eq!(parse("38"), Ok(Some(38)));
        for value in ["-3", "0", "1.25", "9223372036854775808", "a"] {
            assert!(parse(value).is_err());
        }
    }

    #[test]
    fn s038_strict_minor_units_without_floating_rounding() {
        assert_eq!(reserve_minor("10"), Some(1000));
        assert_eq!(reserve_minor("10.01"), Some(1001));
        assert_eq!(reserve_minor("10,5"), Some(1050));
        assert_eq!(submitted_reserve(None, Some("10,5")), Some(1050));
        assert_eq!(submitted_reserve(Some("10,5"), None), Some(1050));
        assert_eq!(submitted_reserve(Some("10"), Some("10")), None);
        assert_eq!(submitted_reserve(None, None), None);
        assert_eq!(reserve_minor("10000000000"), Some(1_000_000_000_000));
        assert_eq!(reserve_minor("10000000000.01"), None);
        for raw in ["0", "-1", "1e2", "1.009", "1..00", "", "NaN"] {
            assert_eq!(reserve_minor(raw), None);
        }
    }

    #[test]
    fn s038_newboo_tabs_show_only_owner_financial_line_facts() {
        let totals = CreatorFinanceTotals {
            wallet_balance_minor: 0,
            combined_balance_minor: 150,
            gross_minor: 200,
            reversed_minor: 50,
            immature_minor: 0,
            mature_minor: 150,
            open_refund_hold_minor: 0,
            reserved_minor: 0,
            available_minor: 150,
        };
        let earned = CreatorEarningLine {
            purchase_id: 38,
            amount_minor: 200,
            share_percent: 60,
            reversed_minor: 50,
            status: "reversed".into(),
            earned_utc: "2026-11-09 10:00".into(),
        };
        let refund = CreatorRefundLine {
            purchase_id: 38,
            amount_minor: 50,
            reversed_utc: "2026-11-09 11:00".into(),
        };
        let stats = render(
            &totals,
            &[earned],
            &[],
            &[],
            "csrf",
            false,
            (FinanceTab::Stats, None),
        )
        .0;
        assert!(stats.contains("Покупка №38"));
        assert!(stats.contains("доля 60%"));
        assert!(stats.contains("Подтверждён возврат"));
        let swapped = CreatorEarningLine {
            purchase_id: 39,
            amount_minor: 200,
            share_percent: 60,
            reversed_minor: 200,
            status: "swapped".into(),
            earned_utc: "2026-11-09 10:00".into(),
        };
        let swap_html = render(
            &totals,
            &[swapped],
            &[],
            &[],
            "csrf",
            false,
            (FinanceTab::Stats, None),
        )
        .0;
        assert!(swap_html.contains("Начисление отменено обменом главы"));
        assert!(stats.contains("Баланс кошелька"));
        assert!(stats.contains(r#"href="/me/finance?tab=stats" aria-current="page""#));
        assert!(stats.contains("Приём заявок на резервирование сейчас выключен"));
        let enabled = render(
            &totals,
            &[],
            &[],
            &[],
            "csrf",
            true,
            (FinanceTab::Stats, None),
        )
        .0;
        assert!(enabled.contains(r#"name="intent_key""#));
        assert!(enabled.contains(r#"id="payout-pc" name="amount_pc""#));
        assert!(!enabled.contains(r#"id="payout-rub""#));
        assert!(stats.contains("Общий расчётный баланс"));
        assert!(stats.contains("href=\"/me/finance?tab=refunds\""));
        assert!(!stats.contains("username"));
        let refunds = render(
            &totals,
            &[],
            std::slice::from_ref(&refund),
            &[],
            "csrf",
            false,
            (FinanceTab::Refunds, None),
        )
        .0;
        assert!(refunds.contains("Покупка №38 · удержано 0,50 PC"));
        assert!(!refunds.contains("доля 60%"));
        let filtered = render(
            &totals,
            &[],
            &[refund],
            &[],
            "csrf",
            false,
            (FinanceTab::Refunds, Some(99)),
        )
        .0;
        assert!(!filtered.contains("Покупка №38"));
        assert!(filtered.contains("В последних операциях такого номера нет"));
        assert!(filtered.contains("Общий расчётный баланс"));
        assert!(!refunds.contains("name=\"intent_key\""));
    }

    #[test]
    fn s038_default_finance_shell_cannot_claim_a_payout() {
        let totals = CreatorFinanceTotals {
            wallet_balance_minor: 0,
            combined_balance_minor: 200,
            gross_minor: 200,
            reversed_minor: 0,
            immature_minor: 200,
            mature_minor: 0,
            open_refund_hold_minor: 0,
            reserved_minor: 0,
            available_minor: 0,
        };
        let html = render(
            &totals,
            &[],
            &[],
            &[],
            "csrf",
            false,
            (FinanceTab::Stats, None),
        )
        .0;
        assert!(html.contains("платёжного провайдера"));
        assert!(!html.contains("Создать заявку на резерв</button>"));
        assert!(!html.contains("name=\"intent_key\""));
        assert!(html.contains("0 PC"));
        assert!(!html.contains("выплата выполнена"));
        let empty = render(
            &totals,
            &[],
            &[],
            &[],
            "csrf",
            true,
            (FinanceTab::Stats, None),
        )
        .0;
        assert!(empty.contains("Сейчас нет доступной суммы для резерва"));
        assert!(!empty.contains("Приём заявок на резервирование сейчас выключен"));
        assert!(!empty.contains(r#"name="intent_key""#));
        let posted = CreatorPayoutRequest {
            id: 77,
            amount_minor: 200,
            state: "posted".into(),
            created_utc: "2026-11-10 00:00".into(),
        };
        let posted_html = render(
            &totals,
            &[],
            &[],
            &[posted],
            "csrf",
            false,
            (FinanceTab::Payouts, None),
        )
        .0;
        assert!(posted_html.contains("Внутренняя проводка создана"));
        assert!(posted_html.contains("банковский перевод не подтверждён"));
        assert!(!posted_html.contains("выплата выполнена"));
    }
}
