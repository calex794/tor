//! Separate administrative view on the existing exposure route.
use super::{report::secure, Runtime};
use crate::pages::admin_shell::audience_layout;
use axum::{http::StatusCode, response::Response};
use std::fmt::Write;
use tokio::time::{timeout_at, Instant};
use tor_recommendations::repositories::exposure::{PgFlowEngine, ReadingSessionReport};

pub(super) async fn page(state: &Runtime, days: i32, deadline: Instant) -> Response {
    let store = PgFlowEngine::new(state.accounts.pool().clone());
    let report = timeout_at(deadline, store.reading_session_report(days))
        .await
        .ok()
        .and_then(Result::ok);
    secure((
        if report.is_some() {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        render(days, report.as_ref()),
    ))
}

fn render(days: i32, report: Option<&ReadingSessionReport>) -> axum::response::Html<String> {
    let mut body = String::from(
        r#"<section class="section"><div class="container audience-books-width"><p class="eyebrow">Администратору сайта</p><h1>Читательские сессии FLOW</h1>"#,
    );
    body.push_str(&crate::flow_navigation::links(days));
    body.push_str(r#"<p><a href="/odmen/audience/exposure">Показы и переходы</a></p>"#);
    for period in [1, 7, 30, 90] {
        write!(
            body,
            r#"<a class="button button--quiet" href="/odmen/audience/exposure?view=reading-sessions&amp;days={period}">{period} дн.</a> "#
        )
        .expect("String");
    }
    body.push_str(r#"<section class="book-section-card"><h2>Завершённые измеренные сессии</h2><p>Сводка по всему сайту. День UTC означает день закрытия сессии, не день чтения. Текущий день неполный. Незакрытые сессии сюда не входят.</p><p>Активное время — оценка по клиентским сигналам. Сессия не равна уникальному человеку. Гостевая сессия относится только к одной загрузке текста, без объединения вкладок или повторных посещений. Гостевые итоги показаны отдельно в составе общего числа. Пустая сессия не доказывает чтение; отсутствующий день не означает нулевую аудиторию. Доля охвата всех читателей неизвестна.</p>"#);
    if let Some(report) = report {
        write!(
            body,
            r#"<p>Дней с итогами: {} из {days}. Снимок Unix UTC: {}.</p>"#,
            report.rows.len(),
            report.checked_at_epoch
        )
        .expect("String");
        if report.rows.is_empty() {
            body.push_str(r#"<p data-testid="flow-reading-empty">Нет сохранённых итогов. Охват неизвестен.</p>"#);
        } else {
            body.push_str(r#"<table data-testid="flow-reading-daily"><thead><tr><th>Дата закрытия UTC</th><th>Сессии</th><th>Видимая вкладка, сек.</th><th>Оценка активности, сек.</th><th>Редакции в сессиях</th><th>Сегменты в сессиях</th><th>Из них гостевые сессии</th><th>Гостевые видимые сек.</th><th>Гостевые активные сек.</th><th>Гостевые редакции</th><th>Гостевые сегменты</th></tr></thead><tbody>"#);
            for row in &report.rows {
                let day = row
                    .close_day
                    .checked_mul(86400)
                    .and_then(|seconds| time::OffsetDateTime::from_unix_timestamp(seconds).ok())
                    .map(|date| date.date().to_string())
                    .unwrap_or_else(|| row.close_day.to_string());
                write!(
                    body,
                    "<tr><td>{day}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    row.sessions,
                    u128::from(row.foreground_slots) * 30,
                    u128::from(row.engaged_slots) * 30,
                    row.edition_count,
                    row.segment_bits,
                    row.guest_sessions,
                    u128::from(row.guest_foreground_slots) * 30,
                    u128::from(row.guest_engaged_slots) * 30,
                    row.guest_edition_count,
                    row.guest_segment_bits
                )
                .expect("String");
            }
            body.push_str("</tbody></table>");
        }
    } else {
        body.push_str(r#"<p role="alert" data-testid="flow-reading-unavailable">Данные временно недоступны. Нули не подставляются.</p>"#);
    }
    body.push_str("<p>Редакции и сегменты суммируются внутри сессий; это не количество уникальных книг или подтверждённых прочтений. Эти показатели не складываются с подтверждёнными стартами и завершениями глав, не доказывают покупки, рекламные конверсии или удержание D7/D30.</p></section></div></section>");
    audience_layout(
        "Читательские сессии FLOW",
        "Агрегаты завершённых сессий",
        &body,
    )
}
