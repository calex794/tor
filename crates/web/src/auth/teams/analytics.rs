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
    let actor = state
        .accounts
        .active_session_user(&session_token_digest(&token))
        .await
        .map_err(|_| Box::new(private_response(StatusCode::SERVICE_UNAVAILABLE, &[])))?
        .ok_or_else(|| Box::new(private_response(Redirect::to("/login"), &[])))?;
    let period =
        TeamPeriod::parse(query.period.as_deref()).map_err(|error| Box::new(team_error(error)))?;
    let report = PgTeamAnalytics::new(state.accounts.pool().clone())
        .report(
            actor,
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
    let (report, actor_id) = match load(&state, &headers, team_id, &query).await {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let mut body = format!(
        "<h1>Аналитика команды: {}</h1>\
         <p>Период UTC: {} — {} ({} дней)</p>\
         <p>Открытия глав не доказывают прочтение. Новые зарегистрированные \
         читатели учитываются при первом открытии книги, не все активные \
         уникальные за период. Сумма по книгам может учитывать человека несколько раз. \
         Покупки — исторические валовые суммы в минимальных единицах \
         исходной валюты, без вычета возвратов; валюты никогда не складываются.</p>\
         <form class=\"auth-form author-width\" method=\"get\" action=\"/me/teams/{team_id}/analytics\">\
         <label>Период <select class=\"ui-select\" name=\"period\">",
        escape_html(&report.team_name),
        report.date_from,
        report.date_to,
        report.period.days(),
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
    body.push_str(
        "</select></label><label>Книга <select class=\"ui-select\" name=\"book_id\"><option value=\"\">Все</option>",
    );
    let view = match state.books.view(actor_id, team_id).await {
        Ok(view) => view,
        Err(error) => return team_error(error),
    };
    for book in &view.linked {
        let selected = if selected_book_id(&query).ok().flatten() == Some(book.id) {
            " selected"
        } else {
            ""
        };
        let _ = write!(
            body,
            "<option value=\"{}\"{}>{}</option>",
            book.id,
            selected,
            escape_html(&book.title)
        );
    }
    body.push_str(
        "</select></label><button class=\"ui-button\" type=\"submit\">Показать</button></form>",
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
    write_row(&mut body, "Итого", &report.totals);
    for book in &report.rows {
        write_row(&mut body, &book.title, &book.numbers);
    }
    body.push_str("</tbody></table></div>");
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
    numbers: &tor_books::repositories::translation_team_analytics::TeamNumbers,
) {
    let _ = write!(
        body,
        "<tr><th scope=\"row\">{}</th><td>{}</td><td>{}</td><td>{}</td><td>{}</td>\
         <td>{}</td><td>{}</td><td>{}</td></tr>",
        escape_html(title),
        numbers.opens,
        numbers.anonymous_opens,
        numbers.first_chapter_opens,
        numbers.new_registered_readers,
        numbers.purchases,
        escape_html(&gross_by_currency(numbers)),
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
    let mut line =
        |kind: &str,
         id: Option<i64>,
         name: &str,
         values: &tor_books::repositories::translation_team_analytics::TeamNumbers| {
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
                values.purchases,
                csv_text(&gross_by_currency(values)),
                values.thanks
            );
        };
    line("total", None, &report.team_name, &report.totals);
    for book in &report.rows {
        line("book", Some(book.id), &book.title, &book.numbers);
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
