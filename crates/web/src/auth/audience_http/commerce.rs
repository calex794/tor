//! Independently authorized canonical sales drilldown; no catalogue scan.
use super::{administrator, secure, AudienceState};
use crate::pages::{admin_shell::audience_layout, escape_html};
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use std::{fmt::Write, time::Duration};
use tokio::time::{timeout_at, Instant};
use tor_commerce::repositories::book_sales::PgBookSales;

mod layer;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SalesQuery {
    days: Option<i32>,
    book_id: Option<i64>,
    layer_id: Option<i64>,
}

pub(super) async fn page(
    State(state): State<AudienceState>,
    headers: HeaderMap,
    query: Result<Query<SalesQuery>, QueryRejection>,
) -> Response {
    let deadline = Instant::now() + Duration::from_millis(950);
    match timeout_at(deadline, administrator(&state, &headers)).await {
        Ok(Ok(())) => {}
        Ok(Err(status)) => return secure(status),
        Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),
    }
    let Ok(Query(query)) = query else {
        return secure(StatusCode::BAD_REQUEST);
    };
    let days = query.days.unwrap_or(7);
    if !matches!(days, 1 | 7 | 30 | 90)
        || query.book_id.is_some_and(|id| id <= 0)
        || query.layer_id.is_some_and(|id| id <= 0)
        || (query.book_id.is_some() && query.layer_id.is_some())
    {
        return secure(StatusCode::BAD_REQUEST);
    }
    let id = query.book_id.map_or_else(String::new, |id| id.to_string());
    let mut body = format!(
        r#"<section class="section"><div class="container"><h1>Продажи и возвраты</h1>{}
        <form class="admin-report-filters" method="get" action="/odmen/audience/commerce">
        <div class="admin-report-field"><label for="sales-book">ID книги</label>
        <input class="ui-input" id="sales-book" name="book_id" type="number" min="1" value="{id}" required></div>
        <div class="admin-report-field"><label for="sales-days">Период</label><select class="ui-input" id="sales-days" name="days">"#,
        crate::flow_navigation::links(days)
    );
    for period in [1, 7, 30, 90] {
        let selected = if period == days { " selected" } else { "" };
        write!(
            body,
            r#"<option value="{period}"{selected}>{period} дн.</option>"#
        )
        .expect("String");
    }
    body.push_str(
        "</select></div><button class=\"ui-button\" type=\"submit\">Показать книгу</button></form>",
    );
    write!(
        body,
        r#"<p><a href="/odmen/audience/commerce?days={days}">Весь сайт</a></p>"#
    )
    .expect("String");
    if let Some(book) = query.book_id {
        let Some(_report) = crate::flow_navigation::admit() else {
            return secure(StatusCode::SERVICE_UNAVAILABLE);
        };
        let sales = PgBookSales::new(state.accounts.pool().clone());
        let report = match timeout_at(
            deadline - Duration::from_millis(100),
            sales.report(book, days, None),
        )
        .await
        {
            Ok(Ok(Some(report))) => Some(report),
            Ok(Ok(None)) => return secure(StatusCode::NOT_FOUND),
            _ => None,
        };
        match timeout_at(deadline, administrator(&state, &headers)).await {
            Ok(Ok(())) => {}
            Ok(Err(status)) => return secure(status),
            Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),
        }
        if let Some(report) = &report {
            write!(body, "<h2>№{book} · {}</h2>", escape_html(&report.title)).expect("String");
        }
        crate::auth::book_reading_stats::sales_section(&mut body, report.as_ref(), true);
    } else {
        let Some(_report) = crate::flow_navigation::admit() else {
            return secure(StatusCode::SERVICE_UNAVAILABLE);
        };
        let sales = PgBookSales::new(state.accounts.pool().clone());
        let report = timeout_at(
            deadline - Duration::from_millis(100),
            sales.site_report(days),
        )
        .await
        .ok()
        .and_then(Result::ok);
        let layer_report = timeout_at(
            deadline - Duration::from_millis(100),
            sales.layer_report(days, query.layer_id),
        )
        .await;
        match timeout_at(deadline, administrator(&state, &headers)).await {
            Ok(Ok(())) => {}
            Ok(Err(status)) => return secure(status),
            Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),
        }
        body.push_str("<h2>Весь сайт</h2><p>Готовая финансовая сводка. Пока история или новые записи ожидают обработки, суммы недоступны. Прямые продажи без Layer.</p>");
        crate::auth::book_reading_stats::sales_section(&mut body, report.as_ref(), true);
        let layer_report = match layer_report {
            Ok(Ok(Some(report))) => Some(report),
            Ok(Ok(None)) => return secure(StatusCode::NOT_FOUND),
            _ => None,
        };
        layer::section(&mut body, days, query.layer_id, layer_report.as_ref());
    }
    body.push_str("</div></section>");
    secure(audience_layout("Продажи", "Подтверждённые операции", &body))
}
