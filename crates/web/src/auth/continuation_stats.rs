//! RET-R03: shared read-only continuation demand tab for owners and site admins.
//! Counts come only from verified requests; no reader identities or editorial states.
use super::{deny, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::{fmt::Write, time::Duration};
use tokio::time::{timeout_at, Instant};
use tor_accounts::services::security::session_token_digest;
use tor_reading::repositories::demand::{ContinuationStatsReport, PgContinuationDemand};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StatsQuery {
    after_waiting: Option<i64>,
    after_book: Option<i64>,
}

impl StatsQuery {
    fn cursor(self) -> Result<Option<(i64, i64)>, StatusCode> {
        match (self.after_waiting, self.after_book) {
            (None, None) => Ok(None),
            (Some(waiting), Some(book)) if waiting >= 0 && book > 0 => Ok(Some((waiting, book))),
            _ => Err(StatusCode::BAD_REQUEST),
        }
    }
}

async fn owner_actor(state: &AuthState, headers: &HeaderMap) -> Result<Option<i64>, StatusCode> {
    let _auth = crate::flow_navigation::admit_auth()
        .await
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    super::session_user(state, headers).await
}

async fn admin_actor(state: &AuthState, headers: &HeaderMap) -> Result<(), StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let _auth = crate::flow_navigation::admit_auth()
        .await
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let verified = state
        .accounts
        .session_actor(&session_token_digest(&token))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !verified.administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

pub(super) async fn owner(
    State(state): State<AuthState>,
    headers: HeaderMap,
    query: Result<Query<StatsQuery>, QueryRejection>,
) -> Response {
    let deadline = Instant::now() + Duration::from_millis(950);
    let work = deadline - Duration::from_millis(100);
    // A live, session-scoped actor is the only source of the owner filter.
    let actor = match timeout_at(work, owner_actor(&state, &headers)).await {
        Ok(Ok(Some(actor))) => actor,
        Ok(Ok(None)) => return private_response(Redirect::to("/login"), &[]),
        Ok(Err(status)) => return deny(status),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let cursor = match query {
        Ok(Query(query)) => match query.cursor() {
            Ok(cursor) => cursor,
            Err(status) => return deny(status),
        },
        Err(_) => return deny(StatusCode::BAD_REQUEST),
    };
    let Some(_report) = crate::flow_navigation::admit() else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let store = PgContinuationDemand::new(state.accounts.pool().clone());
    let report = match timeout_at(work, store.stats_report(Some(actor), cursor)).await {
        Ok(Ok(report)) => report,
        _ => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    match timeout_at(deadline, owner_actor(&state, &headers)).await {
        Ok(Ok(Some(current))) if current == actor => {}
        Ok(Ok(_)) => return deny(StatusCode::UNAUTHORIZED),
        Ok(Err(status)) => return deny(status),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(render(&report, &csrf, false), &cookies)
}

pub(super) async fn administrator(
    State(state): State<AuthState>,
    headers: HeaderMap,
    query: Result<Query<StatsQuery>, QueryRejection>,
) -> Response {
    let deadline = Instant::now() + Duration::from_millis(950);
    let work = deadline - Duration::from_millis(100);
    match timeout_at(work, admin_actor(&state, &headers)).await {
        Ok(Ok(())) => {}
        Ok(Err(status)) => return deny(status),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let cursor = match query {
        Ok(Query(query)) => match query.cursor() {
            Ok(cursor) => cursor,
            Err(status) => return deny(status),
        },
        Err(_) => return deny(StatusCode::BAD_REQUEST),
    };
    let Some(_report) = crate::flow_navigation::admit() else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let store = PgContinuationDemand::new(state.accounts.pool().clone());
    let report = match timeout_at(work, store.stats_report(None, cursor)).await {
        Ok(Ok(report)) => report,
        _ => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    match timeout_at(deadline, admin_actor(&state, &headers)).await {
        Ok(Ok(())) => {}
        Ok(Err(status)) => return deny(status),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(render(&report, &csrf, true), &cookies)
}

fn render(
    report: &ContinuationStatsReport,
    csrf: &str,
    sitewide: bool,
) -> axum::response::Html<String> {
    let base = if sitewide {
        "/odmen/audience/continuations"
    } else {
        "/me/stats/continuations"
    };
    let mut body = format!(
        "<section class=\"me-page\"><div class=\"container{}\">",
        if sitewide { "" } else { " account-layout" }
    );
    if !sitewide {
        body.push_str(&pages::account_navigation("/me/stats/continuations", csrf));
        body.push_str(r#"<div class="account-main flow-reading-report">"#);
    }
    body.push_str(if sitewide {
        "<h1>Продолжения</h1><p class=\"admin-report-back\"><a href=\"/odmen/audience\">← К сводке аудитории</a></p>"
    } else {
        r#"<header class="ui-page-header ui-page-header--stackable">
         <div class="ui-page-header__content"><h1 class="ui-page-header__title">Статистика — Продолжения</h1></div>
         <a class="ui-button ui-button--ghost" href="/me/books">Мои книги</a></header>"#
    });
    let _ = write!(
        body,
        "<section aria-label=\"Сводка запросов\"><dl class=\"admin-report-metrics\">\
         <div class=\"admin-report-metric\"><dt>Ждут продолжения</dt><dd data-metric=\"waiting\">{}</dd></div>\
         <div class=\"admin-report-metric\"><dt>Книг с запросами</dt><dd data-metric=\"waiting-books\">{}</dd></div>\
         <div class=\"admin-report-metric\"><dt>Новых запросов за 7 дней</dt><dd data-metric=\"new-week\">{}</dd></div>\
         <div class=\"admin-report-metric\"><dt>Запросов за всё время</dt><dd data-metric=\"historical\">{}</dd></div>\
         </dl><p>Книг в области отчёта: {}.</p></section>",
        report.total_waiting, report.waiting_books, report.new_seven_days,
        report.historical, report.total_books,
    );
    if report.books.is_empty() {
        body.push_str(r#"<div class="ui-empty-state admin-report-empty"><p class="ui-empty-state__title">На этой странице пока нет книг</p><p class="ui-empty-state__text">Здесь появится статистика запросов на продолжение по каждой книге.</p></div>"#);
    } else {
        append_books(&mut body, report, sitewide);
    }
    if let Some((waiting, book)) = report.next_after {
        let _ = write!(
            body,
            "<p class=\"admin-report-pagination\"><a href=\"{base}?after_waiting={waiting}&amp;after_book={book}\">Следующие книги</a></p>"
        );
    }
    body.push_str("<details class=\"book-section-card admin-report-disclosure\"><summary>Как считаются запросы</summary>\
         <p>«Ждут» — подтверждённые запросы после последней доступной главы. \
         После выхода новой главы текущий счётчик начинается заново, история сохраняется. \
         Повторное нажатие одного читателя на одной главе не увеличивает число.</p></details>");
    body.push_str(if sitewide {
        "</div></section>"
    } else {
        "</div></div></section>"
    });
    if sitewide {
        body = pages::admin_shell::render("/odmen/audience", &body);
    }
    pages::private_account_layout(
        "Продолжения — статистика",
        "Подтверждённые запросы читателей.",
        &body,
    )
}

fn append_books(body: &mut String, report: &ContinuationStatsReport, sitewide: bool) {
    body.push_str(r#"<div class="admin-table-scroll" tabindex="0" role="region" aria-label="Статистика продолжений">"#);
    body.push_str(r#"<table class="admin-table--continuations"><thead><tr>"#);
    body.push_str(r#"<th scope="col">Книга</th>"#);
    if sitewide {
        body.push_str(r#"<th scope="col">Владелец</th>"#);
    }
    body.push_str(
        "<th scope=\"col\">Последняя глава</th><th scope=\"col\">Ждут</th><th scope=\"col\">Новые за 7 дней</th>\
         <th scope=\"col\">Все запросы</th></tr></thead><tbody>",
    );
    for book in &report.books {
        let _ = write!(
            body,
            "<tr><td><a href=\"{}/{}\">{}</a></td>",
            if sitewide { "/books" } else { "/me/books" },
            book.book_id,
            pages::escape_html(&book.title),
        );
        if sitewide {
            let _ = write!(body, "<td>{}</td>", pages::escape_html(&book.owner_name),);
        }
        let chapter = book
            .latest_chapter_no
            .map_or_else(|| "—".to_owned(), |number| number.to_string());
        let _ = write!(
            body,
            "<td>{chapter}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            book.waiting, book.new_seven_days, book.historical
        );
    }
    body.push_str("</tbody></table></div>");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_requires_full_positive_key_and_rejects_extras() {
        assert_eq!(StatsQuery::default().cursor(), Ok(None));
        assert_eq!(
            StatsQuery {
                after_waiting: Some(0),
                after_book: Some(7)
            }
            .cursor(),
            Ok(Some((0, 7)))
        );
        assert!(StatsQuery {
            after_waiting: Some(-1),
            after_book: Some(7)
        }
        .cursor()
        .is_err());
        assert!(StatsQuery {
            after_waiting: Some(1),
            after_book: None
        }
        .cursor()
        .is_err());
    }

    #[test]
    fn html_escapes_hostile_titles_and_hides_reader_identifiers() {
        let report = ContinuationStatsReport {
            books: vec![tor_reading::repositories::demand::ContinuationStatsBook {
                book_id: 3,
                title: "<script>bad()</script>".into(),
                owner_user_id: 1,
                owner_name: "<script>owner</script>".into(),
                latest_chapter_no: Some(51),
                waiting: 4,
                new_seven_days: 2,
                historical: 8,
            }],
            total_books: 1,
            waiting_books: 1,
            total_waiting: 4,
            new_seven_days: 2,
            historical: 8,
            next_after: None,
        };
        let html = render(&report, "csrf", true).0;
        assert!(html.contains("admin-shell__nav"));
        let owner = render(&report, "csrf", false).0;
        assert!(!owner.contains("admin-shell__nav"));
        assert!(!owner.contains("&lt;script&gt;owner"));
        assert!(owner.contains("admin-table-scroll"));
        assert!(owner.contains(r#"href="/me/books/3""#));
        assert_eq!(owner.matches(r#"<th scope="col">"#).count(), 5);
        assert_eq!(html.matches(r#"<th scope="col">"#).count(), 6);
        let mut empty = report;
        empty.books.clear();
        for sitewide in [true, false] {
            let page = render(&empty, "csrf", sitewide).0;
            assert!(page.contains("ui-empty-state"));
            assert!(page.contains("data-metric="));
            assert!(!page.contains("<table"));
            assert!(!page.contains("admin-table-scroll"));
        }
        assert!(html.contains("data-metric=\"waiting\">4"));
        assert!(html.contains("Продолжения"));
        assert!(html.contains("&lt;script&gt;bad()&lt;/script&gt;"));
        assert!(html.contains("&lt;script&gt;owner&lt;/script&gt;"));
        assert!(!html.contains("<script>bad()"));
        assert!(!html.contains("reader_id"));
    }
}
