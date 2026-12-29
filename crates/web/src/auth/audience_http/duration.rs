//! Live public metadata and precomputed reading time. No raw session read.
use super::{secure, AudienceState};
use crate::pages::{admin_shell::audience_layout, escape_html};
use axum::{http::StatusCode, response::Response};
use std::{fmt::Write, time::Duration};
use tokio::time::{timeout_at, Instant};
use tor_recommendations::{
    domain::exposure::ExposureError,
    repositories::exposure::{
        DurationFilter, DurationItem, DurationReport, DurationView, PgFlowEngine,
        ReadingCatalogueSnapshot,
    },
};

mod catalogue;
pub(super) use catalogue::Cache;

pub(super) fn select(
    view: &str,
    book: Option<i64>,
    after: Option<i64>,
    slots: Option<i64>,
) -> Option<DurationView> {
    match (view, book, after, slots) {
        ("duration", None, None, None) => Some(DurationView::Ranked { before: None }),
        ("duration", None, Some(id), Some(time)) if id > 0 && time > 0 => {
            Some(DurationView::Ranked {
                before: Some((time, id)),
            })
        }
        ("catalog", None, after, None) => Some(DurationView::Catalog {
            after: after.unwrap_or(0),
        }),
        ("chapters", Some(book), after, None) => Some(DurationView::Chapters {
            book,
            after: after.unwrap_or(0),
        }),
        _ => None,
    }
}

pub(super) async fn page(
    state: &AudienceState,
    days: i32,
    view: DurationView,
    filter: &DurationFilter,
    deadline: Instant,
) -> Response {
    let store = PgFlowEngine::new(state.accounts.pool().clone());
    let report =
        match timeout_at(deadline, store.filtered_duration_report(days, view, filter)).await {
            Ok(Ok(report)) => report,
            Ok(Err(ExposureError::Invalid)) => return secure(StatusCode::BAD_REQUEST),
            _ => {
                return secure((
                    StatusCode::SERVICE_UNAVAILABLE,
                    audience_layout(
                        "Время чтения",
                        "Сводка временно недоступна",
                        "<p role=\"alert\">Данные не получены. Повторите запрос позже.</p>",
                    ),
                ))
            }
        };
    let snapshot = if !matches!(view, DurationView::Chapters { .. }) && Instant::now() < deadline {
        timeout_at(
            deadline.min(Instant::now() + Duration::from_millis(100)),
            store.reading_catalog_snapshot(days),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .flatten()
    } else {
        None
    };
    let evidence = if matches!(view, DurationView::Chapters { .. }) {
        None
    } else {
        catalogue::evidence(state, days, &report, deadline).await
    };
    secure(audience_layout(
        "Время чтения",
        "По книгам и главам",
        &render(
            days,
            view,
            filter,
            &report,
            snapshot.as_ref(),
            evidence.as_deref(),
        ),
    ))
}

fn duration(slots: i64) -> String {
    format!(
        "{} ч {:02} мин {:02} с",
        slots / 120,
        slots / 2 % 60,
        slots % 2 * 30
    )
}

fn utc(epoch: i64) -> String {
    time::OffsetDateTime::from_unix_timestamp(epoch)
        .map(|t| format!("{} {:02}:{:02}", t.date(), t.hour(), t.minute()))
        .unwrap_or_else(|_| "—".into())
}

fn render(
    days: i32,
    view: DurationView,
    filter: &DurationFilter,
    report: &DurationReport,
    snapshot: Option<&ReadingCatalogueSnapshot>,
    evidence: Option<&catalogue::Evidence>,
) -> String {
    let mut body = format!(
        r#"<section class="section"><div class="container audience-books-width">
        <h1>Время чтения</h1>{}<nav aria-label="Период">"#,
        crate::flow_navigation::links(days)
    );
    let (param, heading) = match view {
        DurationView::Ranked { .. } => ("duration".into(), "По видимому времени".into()),
        DurationView::Catalog { .. } => ("catalog".into(), "Доступные книги по номеру".into()),
        DurationView::Chapters { book, .. } => (
            format!("chapters&amp;book_id={book}"),
            format!("Главы книги №{book}"),
        ),
    };
    let filters = catalogue::params(filter);
    for d in [1, 7, 30, 90] {
        let current = if d == days {
            " aria-current=\"page\""
        } else {
            ""
        };
        write!(
            body,
            r#"<a class="button button--quiet" href="?view={param}&amp;days={d}{filters}"{current}>{d} дн.</a> "#
        )
        .expect("String");
    }
    body.push_str("</nav><h2>По всему сайту</h2>");
    if let Some(site) = report.site {
        write!(
            body,
            r#"<dl class="audience-overview__metrics">
            <div class="admin-report-metric"><dt>Видимое время</dt><dd>{}</dd></div>
            <div class="admin-report-metric"><dt>Оценка активности</dt><dd>{}</dd></div>
            <div class="admin-report-metric"><dt>Из видимого времени у гостей</dt><dd>{}</dd></div>
            <div class="admin-report-metric"><dt>Без однозначной книги</dt><dd>{}</dd></div>
            </dl><p>Последняя запись в сводке за период · {} UTC</p>"#,
            duration(site.visible),
            duration(site.active),
            duration(site.guest_visible),
            duration(site.ambiguous),
            utc(site.updated_at)
        )
        .expect("String");
    } else {
        body.push_str("<p>Нет измерений времени за выбранный период.</p>");
    }
    if report.unverified > 0 || report.pending {
        write!(
            body,
            r#"<p role="status">Данные неполные. Сессий без сверки за дни закрытия — {}. {}</p>"#,
            report.unverified,
            if report.pending {
                "Итоги книг ещё обновляются."
            } else {
                ""
            }
        )
        .expect("String");
    }
    write!(
        body,
        r#"<p>Учитываем полные интервалы по 30 секунд из завершённых сессий. Дата относится к чтению в UTC. Сегодняшний день неполный. Охват всех посетителей неизвестен.</p>
        <nav><a href="?view=duration&amp;days={days}">По времени</a> · <a href="?view=catalog&amp;days={days}">Весь доступный каталог</a> · <a href="/odmen/audience/reading?days={days}">Начала и завершения</a> · <a href="/odmen/audience/exposure?days={days}">Показы</a></nav>
        <h2>{heading}</h2><p>Только публичные книги без возрастных ограничений. Прочерк означает отсутствие измерений. Пересечение вкладок одной сессии учитывается один раз. Время с разными книгами остаётся в общей сводке. У гостя каждая загрузка считается отдельно.</p>"#
    )
    .expect("String");
    let chapters = matches!(view, DurationView::Chapters { .. });
    if !chapters {
        super::render::catalog_snapshot::section(&mut body, days, snapshot, false);
        catalogue::filters(&mut body, days, view, filter);
        catalogue::explain(&mut body, evidence);
    }
    if report.items.is_empty() {
        body.push_str("<p>Нет доступных строк для этого запроса.</p>");
    } else {
        body.push_str(r#"<div class="admin-table-scroll" role="region" aria-label="Время чтения" tabindex="0"><table data-testid="flow-duration"><thead><tr>"#);
        body.push_str(if chapters {
            "<th>Глава</th>"
        } else {
            "<th>Книга</th>"
        });
        body.push_str("<th>Видимое время</th><th>Из него у гостей</th><th>Активность</th><th>Предыдущий период, видимое время</th><th>Обновлено, UTC</th>");
        if !chapters {
            body.push_str(
                "<th>Показы HOME, 24 ч.</th><th>Начала глав</th><th>Завершения глав</th>",
            );
        }
        body.push_str("</tr></thead><tbody>");
        for item in &report.items {
            row(&mut body, item, days, chapters, evidence);
        }
        body.push_str("</tbody></table></div>");
    }
    if report.more
        && let Some(last) = report.items.last()
    {
        let cursor = match (view, last.counts) {
            (DurationView::Ranked { .. }, Some(c)) => format!("&amp;before_slots={}", c.visible),
            _ => String::new(),
        };
        write!(
            body,
            r#"<a rel="next" href="?view={param}&amp;days={days}&amp;after_id={}{cursor}{filters}">Следующие 20</a>"#,
            last.id
        )
        .expect("String");
    }
    body.push_str("</div></section>");
    body
}

fn row(
    body: &mut String,
    item: &DurationItem,
    days: i32,
    chapters: bool,
    evidence: Option<&catalogue::Evidence>,
) {
    let title = escape_html(&item.title);
    let id = item.id;
    body.push_str("<tr><th scope=\"row\">");
    if chapters {
        write!(body, "{id}. {title}").expect("String");
    } else {
        write!(
            body,
            r#"<a href="?view=chapters&amp;days={days}&amp;book_id={id}">{title} · №{id}</a> <a href="/odmen/audience/commerce?days={days}&amp;book_id={id}">Продажи</a>"#
        )
        .expect("String");
    }
    let previous = item.previous_visible.map_or_else(|| "—".into(), duration);
    if let Some(c) = item.counts {
        write!(
            body,
            "</th><td>{}</td><td>{}</td><td>{}</td><td>{previous}</td><td>{}</td>",
            duration(c.visible),
            duration(c.guest_visible),
            duration(c.active),
            utc(c.updated_at)
        )
        .expect("String");
    } else {
        write!(
            body,
            "</th><td>—</td><td>—</td><td>—</td><td>{previous}</td><td>—</td>"
        )
        .expect("String");
    }
    if !chapters {
        catalogue::cells(body, id, evidence);
    }
    body.push_str("</tr>");
}
