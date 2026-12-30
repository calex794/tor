//! Author/team report, separate from the public reader and payment paths.
use super::{book_stats_http::participant, deny, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{rejection::QueryRejection, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::Response,
};
use serde::Deserialize;
use std::{fmt::Write, time::Duration};
use tokio::time::{timeout_at, Instant};
use tor_accounts::services::security::session_token_digest;
use tor_commerce::repositories::book_sales::{BookSalesReport, PgBookSales, SalesPeriod};
use tor_reading::{
    repositories::audience::{
        ChapterContinuationReport, CompletionReturnReport, PgAudience, PublicationTrends,
    },
    services::audience::ClosedBookEvidenceReport,
};
use tor_recommendations::repositories::exposure::{BookReadingReport, DurationItem, PgFlowEngine};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadingQuery {
    days: Option<i32>,
    after: Option<i64>,
}

pub(super) async fn page(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    query: Result<Query<ReadingQuery>, QueryRejection>,
) -> Response {
    let deadline = Instant::now() + Duration::from_millis(950);
    let work = deadline - Duration::from_millis(100);
    let actor = match timeout_at(work, participant(&state, &headers, id)).await {
        Ok(Ok(actor)) => actor,
        Ok(Err(response)) => return *response,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Ok(Query(query)) = query else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let days = query.days.unwrap_or(7);
    let after = query.after.unwrap_or(0);
    if id <= 0 || after < 0 || !matches!(days, 1 | 7 | 30 | 90) {
        return deny(StatusCode::BAD_REQUEST);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let Some(_report) = crate::flow_navigation::admit() else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let digest = session_token_digest(&token);
    let flow = PgFlowEngine::new(state.accounts.pool().clone());
    let report = match timeout_at(
        work,
        flow.book_reading_report(actor, &digest, id, days, after),
    )
    .await
    {
        Ok(Ok(Some(report))) => report,
        Ok(Ok(None)) => return deny(StatusCode::NOT_FOUND),
        _ => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let audience = PgAudience::new(state.accounts.pool().clone());
    let until = time::OffsetDateTime::now_utc()
        .unix_timestamp()
        .div_euclid(3600)
        * 3600;
    let evidence = timeout_at(work, audience.author_book_evidence(days, until, id))
        .await
        .ok()
        .and_then(Result::ok);
    let returns = timeout_at(work, audience.ranking_completion_returns(&[id]))
        .await
        .ok()
        .and_then(Result::ok);
    let sales = PgBookSales::new(state.accounts.pool().clone());
    let finance = timeout_at(work, sales.report(id, days, Some(actor)))
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
    let publication = timeout_at(work, audience.publication_trends(days, Some(id)))
        .await
        .ok()
        .and_then(Result::ok);
    let continuation = timeout_at(work, audience.author_book_continuation(days, id))
        .await
        .ok()
        .and_then(Result::ok);
    // Revocation or transfer during the optional reads must not disclose
    // previously authorized data. No cross-user or cross-role report cache.
    match timeout_at(deadline, participant(&state, &headers, id)).await {
        Ok(Ok(current)) if current == actor => {}
        Ok(Err(response)) => return *response,
        Ok(Ok(_)) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let body = render(
        days,
        &report,
        evidence.as_ref(),
        returns.as_ref(),
        finance.as_ref(),
        publication.as_ref(),
        continuation.as_ref(),
    );
    let mut response = private_response(
        pages::private_account_layout("Чтение и продажи", "Статистика книги", &body),
        &[],
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow, noarchive"),
    );
    response
}

fn slots(n: Option<i64>) -> String {
    n.map_or_else(
        || "—".into(),
        |n| format!("{} ч {:02} мин {:02} с", n / 120, n / 2 % 60, n % 2 * 30),
    )
}

fn duration_cells(body: &mut String, item: &DurationItem) {
    for value in [
        item.counts.map(|c| c.visible),
        item.counts.map(|c| c.active),
        item.counts.map(|c| c.guest_visible),
        item.previous_visible,
    ] {
        write!(body, "<td>{}</td>", slots(value)).expect("String");
    }
}

fn render(
    days: i32,
    report: &BookReadingReport,
    evidence: Option<&ClosedBookEvidenceReport>,
    returns: Option<&CompletionReturnReport>,
    finance: Option<&BookSalesReport>,
    publication: Option<&PublicationTrends>,
    continuation: Option<&ChapterContinuationReport>,
) -> String {
    let id = report.book.id;
    let mut body = format!(
        r#"<section class="section"><div class="container flow-reading-report">
        <header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Чтение и продажи: {}</h1></div></header>
        <p><a href="/me/books">Мои книги</a> · <a href="/books/{id}/stats">Все показатели и CSV</a> · <a href="/me/finance">Личные начисления</a></p>
        <nav aria-label="Период">"#,
        pages::escape_html(&report.book.title)
    );
    for period in [1, 7, 30, 90] {
        let current = if period == days {
            " aria-current=\"page\""
        } else {
            ""
        };
        write!(
            body,
            r#"<a class="ui-button ui-button--ghost" href="?days={period}"{current}>{period} дн.</a> "#
        )
        .expect("String");
    }
    body.push_str(r#"</nav><p>Время измеряется по закрытым сессиям в календарных днях UTC, включая незаконченный текущий день. Гостевое время не означает число людей. Прочерк — нет подтверждённого измерения. Время в нескольких главах не складывается повторно.</p>"#);
    if report.pending {
        body.push_str("<p role=\"status\">Книжный агрегат ожидает обновления.</p>");
    }
    body.push_str(r#"<div class="admin-table-scroll" role="region" tabindex="0" aria-label="Время чтения"><table class="admin-table--flow" data-testid="author-flow-reading"><thead><tr><th scope="col">Книга / глава</th><th scope="col">Видимое время</th><th scope="col">Активность (оценка)</th><th scope="col">Из него у гостей (видимое)</th><th scope="col">Предыдущий период</th></tr></thead><tbody><tr><th scope="row">Вся книга</th>"#);
    duration_cells(&mut body, &report.book);
    body.push_str("</tr>");
    for chapter in &report.chapters {
        write!(
            body,
            "<tr><th scope=\"row\">{}. {}</th>",
            chapter.id,
            pages::escape_html(&chapter.title)
        )
        .expect("String");
        duration_cells(&mut body, chapter);
        body.push_str("</tr>");
    }
    body.push_str("</tbody></table></div>");
    if report.more
        && let Some(last) = report.chapters.last()
    {
        write!(
            body,
            r#"<p><a rel="next" href="?days={days}&amp;after={}">Следующие 20 глав</a></p>"#,
            last.id
        )
        .expect("String");
    }
    body.push_str("<h2>Подтверждённое чтение</h2><p>Начала и завершения — записи C за выбранное число суток до последнего закрытого часа UTC. Это отдельный источник, не доля от видимого времени.</p>");
    for (label, counts) in [
        (
            "Текущий период",
            evidence
                .and_then(|e| e.rows.first())
                .and_then(|r| r.current),
        ),
        (
            "Предыдущий период",
            evidence
                .and_then(|e| e.rows.first())
                .and_then(|r| r.previous),
        ),
    ] {
        let text = counts.map_or_else(
            || "—".into(),
            |c| {
                format!(
                    "{} начал, {} завершений глав",
                    c.starts, c.chapter_completions
                )
            },
        );
        write!(body, "<p>{label}: {text}</p>").expect("String");
    }
    body.push_str("<h2>Возвраты D7 и D30</h2><p>Набор за 30 зрелых календарных дней: доля аккаунтов с подтверждённым завершением другой главы ровно на соответствующий день. Только сопоставимые выборки от 20 аккаунтов; не общая возвращаемость сайта.</p>");
    for horizon in [7, 30] {
        let counts = returns
            .and_then(|r| {
                r.cohorts
                    .iter()
                    .find(|c| c.book_id == id && c.horizon == horizon)
            })
            .and_then(|r| r.counts);
        let text = match counts {
            Some(c) if c.enrolled_pairs >= 20 => {
                format!("{} из {}", c.returned_pairs, c.enrolled_pairs)
            }
            Some(_) => "Малая выборка".into(),
            None => "—".into(),
        };
        write!(body, "<p>D{horizon}: {text}</p>").expect("String");
    }
    publication_section(&mut body, publication);
    continuation_section(&mut body, continuation);
    sales_section(&mut body, finance, false);
    body.push_str("</div></section>");
    body
}

fn money(n: i64) -> String {
    format!("{} PC", crate::pc_amount::amount(n))
}

fn sales_row(body: &mut String, label: &str, data: Option<SalesPeriod>, admin: bool) {
    write!(body, "<tr><th scope=\"row\">{label}</th>").expect("String");
    let values = data.map(|s| {
        let mut cells = vec![
            s.purchases.to_string(),
            money(s.gross_minor),
            format!("{} / {}", s.refunds, money(s.refunded_minor)),
            format!("{} / {}", s.swaps, money(s.swapped_minor)),
            money(s.net_minor),
        ];
        if admin {
            cells.extend([money(s.platform_net_minor), money(s.creator_net_minor)]);
        } else {
            cells.push(s.recipient_net_minor.map_or_else(|| "—".into(), money));
        }
        cells
    });
    let count = if admin { 7 } else { 6 };
    for i in 0..count {
        let value = values
            .as_ref()
            .and_then(|v| v.get(i))
            .map_or("—", String::as_str);
        write!(body, "<td>{value}</td>").expect("String");
    }
    body.push_str("</tr>");
}

pub(super) fn sales_section(body: &mut String, report: Option<&BookSalesReport>, admin: bool) {
    body.push_str(r#"<h2>Прямые продажи глав</h2><p>Только проведённые финансовые записи D, по дате продажи UTC. Возвраты и обмены отнесены к исходной покупке на момент отчёта. Это нетто оборот когорты продаж, а не движение денег за день. Layer здесь не включён.</p><div class="admin-table-scroll" role="region" tabindex="0" aria-label="Продажи"><table class="admin-table--flow" data-testid="flow-book-sales"><thead><tr><th scope="col">Период</th><th scope="col">Покупки</th><th scope="col">Оборот</th><th scope="col">Возвраты, число / сумма</th><th scope="col">Обмены, число / сумма</th><th scope="col">Нетто оборот</th>"#);
    if admin {
        body.push_str(r#"<th scope="col">Нетто комиссия</th>"#);
        body.push_str(r#"<th scope="col">Нетто авторский пул</th>"#);
    } else {
        body.push_str("<th scope=\"col\">Ваши нетто начисления</th>");
    }
    body.push_str("</tr></thead><tbody>");
    sales_row(body, "Текущий", report.and_then(|r| r.current), admin);
    sales_row(body, "Предыдущий", report.and_then(|r| r.previous), admin);
    body.push_str("</tbody></table></div><p>Начисления не означают вывод денег. Конверсия в покупку не рассчитана: нет подтверждённой связанной когорты показов и покупок. Прочерк — источник недоступен или превышен лимит точного расчёта.</p>");
}

pub(super) fn publication_section(body: &mut String, report: Option<&PublicationTrends>) {
    body.push_str(r#"<h2>Публикации и запросы продолжения</h2><p>Два равных периода завершённых суток UTC. Первые выпуски глав и сохранённые явные запросы продолжения, не просмотры и не переходы. Удалённые исходные записи не восстанавливаются. Прочерк — нет полной сводки либо превышен лимит.</p><div class="admin-table-scroll" role="region" tabindex="0" aria-label="Динамика публикаций"><table class="admin-table--flow" data-testid="flow-publication-trends"><thead><tr><th scope="col">Период</th><th scope="col">Первые выпуски глав</th><th scope="col">Запросы продолжения</th></tr></thead><tbody>"#);
    for (label, period) in [
        ("Текущий", report.map(|r| &r.current)),
        ("Предыдущий", report.map(|r| &r.previous)),
    ] {
        let value = |n: Option<i64>| n.map_or_else(|| "—".into(), |n| n.to_string());
        write!(
            body,
            "<tr><th scope=\"row\">{label}</th><td>{}</td><td>{}</td></tr>",
            value(period.and_then(|p| p.releases)),
            value(period.and_then(|p| p.requests))
        )
        .expect("String");
    }
    body.push_str("</tbody></table></div>");
    if let Some(report) = report {
        write!(
            body,
            "<p>До {} (не включая). Снимки: {} — {}.</p>",
            pages::escape_html(&report.until_day),
            pages::escape_html(report.oldest_snapshot.as_deref().unwrap_or("—")),
            pages::escape_html(report.newest_snapshot.as_deref().unwrap_or("—"))
        )
        .expect("String");
    }
}

fn continuation_section(body: &mut String, report: Option<&ChapterContinuationReport>) {
    body.push_str(r#"<section data-testid="flow-chapter-continuation"><h2>Продолжение чтения</h2><p>Доля зарегистрированных аккаунтов с подтверждённым началом другой главы этой же книги в течение 7 суток после первого завершения в выбранном зрелом периоде. Это не обязательно следующая по номеру глава, не гостевой трафик и не переход по кнопке. Минимум 20 аккаунтов для вывода.</p>"#);
    if let Some(report) = report {
        write!(
            body,
            "<p>Когорты завершений до {} (не включая), окно наблюдения 7 суток.</p>",
            pages::escape_html(&report.mature_until_day)
        )
        .expect("String");
    }
    for (label, counts) in [
        ("Текущая когорта", report.and_then(|r| r.current)),
        ("Предыдущая когорта", report.and_then(|r| r.previous)),
    ] {
        let value = match counts {
            Some(c) if c.enrolled >= 20 => {
                format!(
                    "{} из {} ({:.1} %)",
                    c.continued,
                    c.enrolled,
                    c.continued as f64 * 100.0 / c.enrolled as f64
                )
            }
            Some(_) => "Малая выборка".into(),
            None => "Нет полной подтверждённой выборки".into(),
        };
        write!(body, "<p>{label}: {value}</p>").expect("String");
    }
    body.push_str("</section>");
}
