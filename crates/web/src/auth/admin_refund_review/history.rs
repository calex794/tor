//! Read-only finance history; shares the existing administrator GET route.
use super::{Cursor, navigation, purchase_time_msk};
use crate::{auth_cookies::private_response, pages};
use axum::{
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use std::fmt::Write as _;
use tor_commerce::repositories::refund_admin_review::{
    FinanceHistoryCursor, FinanceHistoryPage, FinanceHistoryRow,
};

const PATH: &str = "/odmen/finance/refunds?tab=history";
const FILTERS: &[(&str, &str)] = &[
    ("all", "Все решения"),
    ("refund", "Возвраты"),
    ("payout", "Выплаты"),
];

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Filter {
    pub(super) kind: Option<i16>,
    pub(super) user_id: Option<i64>,
    pub(super) before: Option<FinanceHistoryCursor>,
    pub(super) after: Option<FinanceHistoryCursor>,
}

fn positive(raw: &str) -> Result<i64, StatusCode> {
    raw.parse::<i64>()
        .ok()
        .filter(|id| *id > 0 && raw.bytes().all(|b| b.is_ascii_digit()))
        .ok_or(StatusCode::BAD_REQUEST)
}

impl Filter {
    pub(super) fn parse(query: &Cursor) -> Result<Self, StatusCode> {
        if query.before.is_some()
            || query.after.is_some()
            || (query.history_before.is_some() && query.history_after.is_some())
            || query.q.is_some()
            || query.status.is_some()
            || query.purchase_id.is_some()
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let kind = match query.kind.as_deref().unwrap_or("all") {
            "all" => None,
            "refund" => Some(1),
            "payout" => Some(2),
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        let user_id = match query.user_id.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(raw) => Some(positive(raw)?),
        };
        let raw_cursor = query.history_before.as_ref().or(query.history_after.as_ref());
        let anchor = if let Some(raw) = raw_cursor {
            if raw.len() > 45 {
                return Err(StatusCode::BAD_REQUEST);
            }
            let mut parts = raw.split(':');
            let micros = positive(parts.next().ok_or(StatusCode::BAD_REQUEST)?)?;
            let cursor_kind = match parts.next() {
                Some("1") => 1,
                Some("2") => 2,
                _ => return Err(StatusCode::BAD_REQUEST),
            };
            let id = positive(parts.next().ok_or(StatusCode::BAD_REQUEST)?)?;
            if parts.next().is_some() || kind.is_some_and(|value| value != cursor_kind) {
                return Err(StatusCode::BAD_REQUEST);
            }
            Some(FinanceHistoryCursor {
                micros,
                kind: cursor_kind,
                id,
            })
        } else {
            None
        };
        Ok(Self {
            kind,
            user_id,
            before: if query.history_before.is_some() { anchor } else { None },
            after: if query.history_after.is_some() { anchor } else { None },
        })
    }

    fn kind_name(&self) -> &'static str {
        match self.kind {
            Some(1) => "refund",
            Some(2) => "payout",
            _ => "all",
        }
    }

    fn path(&self, cursor: Option<FinanceHistoryCursor>, newer: bool) -> String {
        let mut path = format!("{PATH}&kind={}", self.kind_name());
        if let Some(cursor) = cursor {
            let name = if newer { "history_after" } else { "history_before" };
            write!(path, "&{name}={}:{}:{}", cursor.micros, cursor.kind, cursor.id)
                .expect("history cursor");
        }
        if let Some(id) = self.user_id {
            write!(path, "&user_id={id}").expect("history user filter");
        }
        path
    }

    fn form(&self) -> String {
        let mut html = String::from(
            r#"<form method="get" action="/odmen/finance/refunds" class="admin-form ui-form-panel">
            <input type="hidden" name="tab" value="history">
            <label for="finance-kind">Тип операции</label>
            <select id="finance-kind" class="ui-input" name="kind">"#,
        );
        for &(value, title) in FILTERS {
            let selected = if self.kind_name() == value { " selected" } else { "" };
            write!(html, r#"<option value="{value}"{selected}>{title}</option>"#)
                .expect("history filter");
        }
        write!(
            html,
            r#"</select>
            <label for="finance-user">Точный ID пользователя</label>
            <input id="finance-user" class="ui-input" name="user_id" inputmode="numeric"
                   maxlength="19" pattern="[0-9]+" value="{}">
            <button type="submit" class="ui-button">Применить</button>
            <a href="/odmen/finance/refunds?tab=history">Сбросить</a></form>"#,
            self.user_id.map_or_else(String::new, |id| id.to_string()),
        )
        .expect("history user");
        html
    }
}

fn render_row(row: &FinanceHistoryRow) -> String {
    let (kind, label) = match (row.kind, row.state.as_str()) {
        (1, "approved") => ("refund", "Возврат одобрен"),
        (1, "rejected") => ("refund", "Возврат отклонён"),
        (2, "posted") => ("payout", "Внутренняя проводка"),
        (2, "rejected") => ("payout", "Заявка на выплату отклонена"),
        _ => ("unknown", "Неизвестное состояние"),
    };
    let mut html = format!(
        r#"<article class="admin-record" id="finance-{kind}-{}">
        <h2>{label} · заявка №{}</h2>
        <p><a href="/odmen/users?user_id={}&amp;tab=finance">Пользователь #{}</a> · {}</p>
        <p>Исходная сумма: {} PC</p>"#,
        row.id,
        row.id,
        row.user_id,
        row.user_id,
        pages::escape_html(&purchase_time_msk(&row.decided_utc)),
        crate::pc_amount::amount(row.amount_minor),
    );
    let movement = match (row.kind, row.state.as_str(), row.posted_minor) {
        (1, "approved", Some(amount)) if amount == row.amount_minor => {
            format!("Зачислено во внутренний кошелёк: {} PC", crate::pc_amount::amount(amount))
        }
        (2, "posted", Some(amount)) if amount == row.amount_minor => {
            format!("Списано из внутреннего кошелька: {} PC. Банковский перевод не подтверждён", crate::pc_amount::amount(amount))
        }
        (1 | 2, "rejected", None) => "По этому решению проводки нет".to_owned(),
        _ => "Финансовая проводка не подтверждена".to_owned(),
    };
    write!(html, "<p>{movement}</p>").expect("history movement");
    if let Some(purchase) = row.purchase_id {
        write!(
            html,
            r#"<p><a href="/odmen/finance/refunds?status=all&amp;purchase_id={purchase}">Покупка №{purchase}</a></p>"#
        )
        .expect("history purchase");
    }
    if row.kind == 2 {
        write!(
            html,
            r#"<p><a href="/odmen/finance/payouts?status=all&amp;user_id={}">Заявки получателя</a></p>"#,
            row.user_id
        )
        .expect("history payout link");
    }
    if let Some(case_id) = row.support_id {
        write!(
            html,
            r#"<p><a href="/odmen/support/{case_id}">Обращение №{case_id}</a></p>"#
        )
        .expect("history support");
    }
    let actor = row.actor_id.map_or_else(|| "Неизвестен".to_owned(), |id| format!("#{id}"));
    write!(
        html,
        "<p>Администратор: {actor} · {}</p></article>",
        pages::escape_html(row.reason.as_deref().unwrap_or("Причина не зафиксирована")),
    )
    .expect("history reason");
    html
}

pub(super) fn render(filter: Filter, page: FinanceHistoryPage) -> Response {
    let mut content = filter.form();
    if page.rows.is_empty() {
        content.push_str(r#"<p class="admin-report-empty">Завершённых решений нет.</p>"#);
    }
    for row in &page.rows {
        content.push_str(&render_row(row));
    }
    let previous = page.previous.map(|cursor| filter.path(Some(cursor), true));
    let next = page.next.map(|cursor| filter.path(Some(cursor), false));
    content.push_str(&navigation::pagination(
        &filter.path(None, false),
        previous.as_deref(),
        next.as_deref(),
        filter.before.is_some() || filter.after.is_some(),
    ));
    let mut response = private_response(
        pages::layout(
            "История финансовых решений — администратор",
            "История возвратов и внутренних решений по выплатам.",
            &pages::admin_shell::render(
                PATH,
                &format!(
                    r#"<section class="me-page"><div class="container">
                    <header class="ui-page-header"><h1>История финансовых решений</h1></header>
                    <p>Завершённые решения по возвратам и выплатам. Это не полный журнал
                    кошелька и не подтверждение банковских перечислений.</p>
                    {content}</div></section>"#
                ),
            ),
        ),
        &[],
    )
    .into_response();
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_is_typed_and_keeps_source_and_user_filters() {
        let mut query = Cursor {
            kind: Some("refund".into()),
            user_id: Some("7".into()),
            history_before: Some("1800000000000000:1:4".into()),
            ..Cursor::default()
        };
        let filter = Filter::parse(&query).unwrap();
        assert_eq!(
            filter.path(filter.before, false),
            "/odmen/finance/refunds?tab=history&kind=refund&history_before=1800000000000000:1:4&user_id=7"
        );
        query.history_before = Some("1800000000000000:2:4".into());
        assert_eq!(Filter::parse(&query), Err(StatusCode::BAD_REQUEST));
        query.history_before = Some("0:1:4".into());
        assert_eq!(Filter::parse(&query), Err(StatusCode::BAD_REQUEST));
        query.history_before = Some("1800000000000000:1:4:5".into());
        assert_eq!(Filter::parse(&query), Err(StatusCode::BAD_REQUEST));
    }
}
