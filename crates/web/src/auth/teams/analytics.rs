//! S029: Team analytics HTML and CSV share the same filtered PostgreSQL read model.
use super::{page as render_team_page, team_error, TeamState};
use crate::auth_cookies::private_response;
use crate::pages::escape_html;
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::translation_team_analytics::{
    PgTeamAnalytics, TeamAnalyticsReport, TeamPeriod,
};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReportQuery {
    period: Option<String>,
    book_id: Option<String>,
}

fn selected_book_id(
    query: &ReportQuery,
) -> Result<Option<i64>, tor_books::services::translation_teams::TeamError> {
    use tor_books::services::translation_teams::TeamError;
    match query.book_id.as_deref() {
        None | Some("") => Ok(None),
        Some(raw) if raw.len() <= 19 => raw
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0)
            .map(Some)
            .ok_or(TeamError::Invalid),
        _ => Err(TeamError::Invalid),
    }
}

async fn load(
    state: &TeamState,
    headers: &HeaderMap,
    team_id: i64,
    query: &ReportQuery,
) -> Result<(TeamAnalyticsReport, i64), Box<Response>> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or_else(|| Box::new(private_response(Redirect::to("/login"), &[])))?;
    let digest = session_token_digest(&token);
    let actor = state
        .accounts
        .active_session_user(&digest)
        .await
        .map_err(|_| Box::new(private_response(StatusCode::SERVICE_UNAVAILABLE, &[])))?
        .ok_or_else(|| Box::new(private_response(Redirect::to("/login"), &[])))?;
    let period =
        TeamPeriod::parse(query.period.as_deref()).map_err(|error| Box::new(team_error(error)))?;
    let report = PgTeamAnalytics::new(state.accounts.pool().clone())
        .report(
            actor,
            &digest,
            team_id,
            selected_book_id(query).map_err(|error| Box::new(team_error(error)))?,
            period,
        )
        .await
        .map_err(|error| Box::new(team_error(error)))?;
    Ok((report, actor))
}

fn gross_by_currency(
    numbers: &tor_books::repositories::translation_team_analytics::TeamNumbers,
) -> String {
    if numbers.gross_by_currency_minor.is_empty() {
        return "—".to_owned();
    }
    numbers
        .gross_by_currency_minor
        .iter()
        .map(|(currency, minor)| format!("{currency}:{minor}"))
        .collect::<Vec<_>>()
        .join(" | ")
}

pub(super) async fn page(
    State(state): State<TeamState>,
    Path(team_id): Path<i64>,
    Query(query): Query<ReportQuery>,
    headers: HeaderMap,
) -> Response {
    let (report, _) = match load(&state, &headers, team_id, &query).await {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let mut body = format!(
        r#"<header class="ui-page-header"><div class="ui-page-header__content">
<h1 class="ui-page-header__title">Аналитика команды: {}</h1>
<p class="ui-page-header__text">Период UTC: {} — {} ({} дней)</p></div>
<a class="ui-button ui-button--ghost" href="/me/teams/{team_id}">К команде</a></header>
<section class="book-section-card team-report">
<dl class="team-storefront__stats team-report__totals">
<div><dt>Книги в отчёте</dt><dd>{}</dd></div>
<div><dt>Открытия глав</dt><dd>{}</dd></div>
<div><dt>Новые читатели</dt><dd>{}</dd></div>
<div><dt>Первые открытия</dt><dd>{}</dd></div>
<div><dt>Анонимные открытия</dt><dd>{}</dd></div>
<div><dt>Спасибо</dt><dd>{}</dd></div></dl>
<details><summary>Как считаются показатели</summary>
<p>Открытия глав не доказывают прочтение. Новые зарегистрированные читатели учитываются при первом открытии книги; сумма по книгам может учитывать человека несколько раз. Покупки — исторические валовые суммы в минимальных единицах исходной валюты, без вычета возвратов; валюты не складываются. Для книг, у которых сменился владелец, финансовые показатели не раскрываются; итог включает только прежний разрешённый финансовый состав.</p></details>
<form class="team-report__filters" method="get" action="/me/teams/{team_id}/analytics">
<label>Период <select class="ui-select" name="period">"#,
        escape_html(&report.team_name),
        report.date_from,
        report.date_to,
        report.period.days(),
        report.rows.len(),
        report.totals.opens,
        report.totals.new_registered_readers,
        report.totals.first_chapter_opens,
        report.totals.anonymous_opens,
        report.totals.thanks,
    );
    for (period, label) in [("7d", "7 дней"), ("30d", "30 дней"), ("90d", "90 дней")] {
        let selected = if period == report.period.code() {
            " selected"
        } else {
            ""
        };
        let _ = write!(
            body,
            "<option value=\"{period}\"{selected}>{label}</option>"
        );
    }
    let selected_id = selected_book_id(&query).ok().flatten();
    let _ = write!(
        body,
        r#"</select></label><label>ID книги (необязательно)<input class="ui-input" name="book_id" inputmode="numeric" pattern="[0-9]+" maxlength="19" value="{}"></label><button class="ui-button" type="submit">Показать</button><a class="ui-button ui-button--ghost" href="/me/teams/{team_id}/analytics?period={}">Все книги</a></form>"#,
        selected_id.map_or_else(String::new, |id| id.to_string()),
        report.period.code()
    );
    let mut csv_url = format!(
        "/me/teams/{team_id}/analytics.csv?period={}",
        report.period.code()
    );
    if let Some(id) = selected_book_id(&query).ok().flatten() {
        let _ = write!(csv_url, "&book_id={id}");
    }
    let _ = write!(
        body,
        "<p><a href=\"{}\">Выгрузить этот же фильтр в CSV</a></p>",
        escape_html(&csv_url)
    );
    body.push_str(
        "<p class=\"author-report-help\" id=\"report-scroll-help\">Прокрутите таблицу вправо, чтобы увидеть остальные показатели. Можно использовать клавиши со стрелками.</p>\
         <div class=\"audience-hours-scroll\" role=\"region\" tabindex=\"0\" aria-label=\"Показатели по книгам\" aria-describedby=\"report-scroll-help\">\
         <table class=\"audience-hours-table author-report-table\"><thead><tr><th scope=\"col\">Книга</th><th scope=\"col\">Открытия</th><th scope=\"col\">Анонимные открытия</th>\
         <th scope=\"col\">Первые открытия глав</th><th scope=\"col\">Новые зарегистрированные читатели</th>\
         <th scope=\"col\">Покупки</th><th scope=\"col\">Валовые суммы по валютам (мин. ед.)</th><th scope=\"col\">Спасибо</th></tr></thead><tbody>",
    );
    let any_finance = report.rows.iter().any(|book| book.financial_included);
    write_row(&mut body, "Итого", None, &report.totals, any_finance);
    for book in &report.rows {
        let filter = format!(
            "/me/teams/{team_id}/analytics?period={}&book_id={}",
            report.period.code(),
            book.id
        );
        write_row(
            &mut body,
            &book.title,
            Some(&filter),
            &book.numbers,
            book.financial_included,
        );
    }
    if report.rows.is_empty() {
        body.push_str(r#"<tr><td colspan="8">Нет книг в отчёте.</td></tr>"#);
    }
    body.push_str("</tbody></table></div></section>");
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    render_team_page(
        "Аналитика команды",
        &crate::pages::account_workspace(
            &format!("/me/teams/{team_id}/analytics"),
            &csrf,
            "author-workspace team-workspace",
            &body,
        ),
        &cookies,
    )
}

fn write_row(
    body: &mut String,
    title: &str,
    filter: Option<&str>,
    numbers: &tor_books::repositories::translation_team_analytics::TeamNumbers,
    financial_included: bool,
) {
    let title = escape_html(title);
    let title = filter.map_or_else(
        || title.clone(),
        |url| format!(r#"<a href="{}">{title}</a>"#, escape_html(url)),
    );
    let purchases = if financial_included {
        numbers.purchases.to_string()
    } else {
        "—".into()
    };
    let gross = if financial_included {
        gross_by_currency(numbers)
    } else {
        "—".into()
    };
    let _ = write!(
        body,
        "<tr><th scope=\"row\">{}</th><td>{}</td><td>{}</td><td>{}</td><td>{}</td>\
         <td>{}</td><td>{}</td><td>{}</td></tr>",
        title,
        numbers.opens,
        numbers.anonymous_opens,
        numbers.first_chapter_opens,
        numbers.new_registered_readers,
        purchases,
        escape_html(&gross),
        numbers.thanks
    );
}

fn csv_text(raw: &str) -> String {
    let value = if matches!(
        raw.trim_start().chars().next(),
        Some('=' | '+' | '-' | '@' | '\t' | '\r')
    ) {
        format!("'{raw}")
    } else {
        raw.to_owned()
    };
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn csv(report: &TeamAnalyticsReport) -> String {
    let mut content = String::from(
        "\u{feff}row_type;period_from_utc;period_to_utc;book_id;title;opens;anonymous_opens;first_chapter_opens;new_registered_readers;chapter_purchases;gross_by_currency_minor;thanks\r\n",
    );
    let mut line = |kind: &str,
                    id: Option<i64>,
                    name: &str,
                    values: &tor_books::repositories::translation_team_analytics::TeamNumbers,
                    financial_included: bool| {
        let _ = write!(
            content,
            "{};{};{};{};{};{};{};{};{};{};{};{}\r\n",
            csv_text(kind),
            report.date_from,
            report.date_to,
            id.map(|x| x.to_string()).unwrap_or_default(),
            csv_text(name),
            values.opens,
            values.anonymous_opens,
            values.first_chapter_opens,
            values.new_registered_readers,
            if financial_included {
                values.purchases.to_string()
            } else {
                String::new()
            },
            if financial_included {
                csv_text(&gross_by_currency(values))
            } else {
                String::new()
            },
            values.thanks
        );
    };
    line(
        "total",
        None,
        &report.team_name,
        &report.totals,
        report.rows.iter().any(|book| book.financial_included),
    );
    for book in &report.rows {
        line(
            "book",
            Some(book.id),
            &book.title,
            &book.numbers,
            book.financial_included,
        );
    }
    content
}

pub(super) async fn export(
    State(state): State<TeamState>,
    Path(team_id): Path<i64>,
    Query(query): Query<ReportQuery>,
    headers: HeaderMap,
) -> Response {
    let (report, _) = match load(&state, &headers, team_id, &query).await {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let mut response = private_response(Html(csv(&report)), &[]);
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"team-analytics.csv\""),
    );
    response.headers_mut().insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn s029_csv_escapes_formula_and_multiline_text() {
        assert_eq!(
            selected_book_id(&ReportQuery {
                period: None,
                book_id: Some(String::new()),
            })
            .unwrap(),
            None
        );
        assert!(selected_book_id(&ReportQuery {
            period: None,
            book_id: Some("-1".to_owned()),
        })
        .is_err());
        assert_eq!(csv_text("=SUM(A1)"), "\"'=SUM(A1)\"");
        assert_eq!(csv_text("  +evil"), "\"'  +evil\"");
        assert_eq!(csv_text("Hello \"Team\""), "\"Hello \"\"Team\"\"\"");
        assert_eq!(
            TeamPeriod::parse(Some("1d")).unwrap_err(),
            tor_books::services::translation_teams::TeamError::Invalid
        );
    }
}
