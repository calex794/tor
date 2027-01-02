//! ADMIN-REDESIGN 05a: audited refund queue presentation.
//! Financial decisions remain in the existing command handlers.
use super::{approval, purchase_time_msk, rejection, Cursor};
use crate::{auth::AuthState, pages};
use axum::http::{HeaderMap, StatusCode};
use std::fmt::Write as _;
use tor_commerce::repositories::refund_admin_review::{
    AdminRefundRequest, PgRefundAdminReview, RefundAdminViewError,
};

const PATH: &str = "/odmen/finance/refunds";
const FILTERS: &[(&str, &str)] = &[
    ("pending", "Ожидающие решения"),
    ("processing", "Обрабатываются"),
    ("approved", "Одобренные"),
    ("rejected", "Отклонённые"),
    ("all", "Все заявки"),
];

#[derive(Debug, PartialEq, Eq)]
struct Filter {
    status: &'static str,
    purchase_id: Option<i64>,
}

impl Filter {
    fn parse(query: &Cursor) -> Result<Self, StatusCode> {
        let status = match query.status.as_deref().unwrap_or("pending") {
            "pending" => "pending",
            "processing" => "processing",
            "approved" => "approved",
            "rejected" => "rejected",
            "all" => "all",
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        let purchase_id = match query.purchase_id.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(raw) => Some(
                raw.parse::<i64>()
                    .ok()
                    .filter(|id| *id > 0 && raw.bytes().all(|b| b.is_ascii_digit()))
                    .ok_or(StatusCode::BAD_REQUEST)?,
            ),
        };
        Ok(Self {
            status,
            purchase_id,
        })
    }

    fn state(&self) -> Option<&'static str> {
        (self.status != "all").then_some(self.status)
    }

    fn next_path(&self, before: i64) -> String {
        let mut path = format!("{PATH}?status={}&before={before}", self.status);
        if let Some(id) = self.purchase_id {
            write!(path, "&purchase_id={id}").expect("purchase filter");
        }
        path
    }

    fn form(&self) -> String {
        let mut html = format!(
            r#"<form method="get" action="{PATH}" class="admin-form ui-form-panel">
            <label for="refund-status">Статус заявки</label>
            <select class="ui-input" name="status" id="refund-status">"#
        );
        for &(value, label) in FILTERS {
            let selected = if self.status == value { " selected" } else { "" };
            write!(html, r#"<option value="{value}"{selected}>{label}</option>"#)
                .expect("static refund filter");
        }
        write!(
            html,
            r#"</select>
            <label for="refund-purchase-id">Точный ID покупки</label>
            <input class="ui-input" id="refund-purchase-id" name="purchase_id"
                   inputmode="numeric" pattern="[0-9]+" maxlength="19" value="{}">
            <button type="submit" class="ui-button">Применить</button>
            <a href="{PATH}">Сбросить</a></form>"#,
            self.purchase_id.map_or_else(String::new, |id| id.to_string()),
        )
        .expect("refund purchase filter");
        html
    }
}

fn status_label(state: &str) -> &'static str {
    match state {
        "pending" => "Ожидает решения",
        "processing" => "Обрабатывается",
        "approved" => "Одобрена",
        "rejected" => "Отклонена",
        _ => "Неизвестное состояние",
    }
}

fn render_request(
    row: &AdminRefundRequest,
    csrf: &str,
    allow_approve: bool,
    allow_reject: bool,
) -> String {
    let mut html = format!(
        r#"<article class="admin-record" id="refund-{}">
        <h2>Заявка №{} — {}</h2>
        <div class="admin-record__meta">
        <p><a href="/odmen/users?user_id={}&amp;tab=finance">{} (#{})</a></p>
        <p>{} / {}</p>
        <p>Покупка №{} · {} PC · заявка {}</p>
        <p>Доступ к главе: {} · Отозван: {}</p></div>
        <p>Основание: {}</p>"#,
        row.id,
        row.id,
        status_label(&row.state),
        row.buyer_user_id,
        pages::escape_html(&row.buyer_name),
        row.buyer_user_id,
        pages::escape_html(&row.book_title),
        pages::escape_html(&row.chapter_title),
        row.purchase_id,
        crate::pc_amount::amount(row.amount_minor),
        pages::escape_html(&purchase_time_msk(&row.created_utc)),
        if row.first_exposed { "выдавался" } else { "ещё не выдавался" },
        if row.revoked { "да" } else { "нет" },
        pages::escape_html(&row.reason),
    );
    if let Some(case_id) = row.support_conversation_id {
        write!(
            html,
            r#"<p><a href="/odmen/support/{case_id}">Обращение в поддержку №{case_id}</a></p>"#
        )
        .expect("support case link");
    }
    if let (Some(actor), Some(reason), Some(stamp)) =
        (row.decision_actor_id, &row.decision_reason, &row.decided_utc)
    {
        write!(
            html,
            "<p>Решение: администратор #{actor} · {} · {}</p>",
            pages::escape_html(&purchase_time_msk(stamp)),
            pages::escape_html(reason),
        )
        .expect("refund decision history");
    }
    if row.state == "pending" && !row.revoked {
        // A support exception is bound to the initiating administrator.
        // The existing command independently checks authority and eligibility.
        if allow_approve && row.support_owned && row.support_conversation_id.is_some() {
            html.push_str(&approval::support_form(row.id, row.revision, csrf));
        }
        if allow_reject {
            html.push_str(&rejection::form(row.id, row.revision, csrf));
        }
    }
    html.push_str("</article>");
    html
}

pub(super) async fn render(
    state: &AuthState,
    headers: &HeaderMap,
    digest: &[u8; 32],
    query: &Cursor,
) -> Result<(String, Vec<String>), StatusCode> {
    let filter = Filter::parse(query)?;
    let page = PgRefundAdminReview::new(state.accounts.pool().clone())
        .filtered(digest, query.before, filter.state(), filter.purchase_id)
        .await
        .map_err(|error| match error {
            RefundAdminViewError::NotFound => StatusCode::FORBIDDEN,
            RefundAdminViewError::InvalidCursor => StatusCode::BAD_REQUEST,
            RefundAdminViewError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })?;
    let allow_approve = approval::enabled(state);
    let allow_reject = rejection::enabled(state);
    let (csrf, cookies) = if allow_approve || allow_reject {
        state.cookies.csrf_for_page(headers)
    } else {
        (String::new(), Vec::new())
    };
    let mut html = filter.form();
    if page.requests.is_empty() {
        html.push_str(r#"<p class="admin-report-empty">Заявок по выбранным условиям нет.</p>"#);
    }
    for row in &page.requests {
        html.push_str(&render_request(row, &csrf, allow_approve, allow_reject));
    }
    if page.has_more
        && let Some(last) = page.requests.last()
    {
        write!(
            html,
            r#"<p class="admin-report-pagination"><a href="{}">Следующие заявки</a></p>"#,
            pages::escape_html(&filter.next_path(last.id)),
        )
        .expect("refund cursor");
    }
    Ok((html, cookies))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_validates_status_purchase_and_preserves_cursor() {
        let mut query = Cursor::default();
        assert_eq!(Filter::parse(&query).unwrap().state(), Some("pending"));
        query.status = Some("approved".into());
        query.purchase_id = Some("17".into());
        let filter = Filter::parse(&query).unwrap();
        assert_eq!(
            filter.next_path(9),
            "/odmen/finance/refunds?status=approved&before=9&purchase_id=17"
        );
        query.purchase_id = Some("0".into());
        assert_eq!(Filter::parse(&query), Err(StatusCode::BAD_REQUEST));
        query.purchase_id = Some(String::new());
        query.status = Some("all".into());
        assert_eq!(Filter::parse(&query).unwrap().state(), None);
        query.status = Some("invalid".into());
        assert_eq!(Filter::parse(&query), Err(StatusCode::BAD_REQUEST));
    }
}
