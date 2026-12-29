//! Retained chapter facts only. Never join these periods to browser sessions.
use super::{render::time, secure, AudienceState};
use crate::pages::admin_shell::audience_layout;
use axum::{http::StatusCode, response::Response};
use std::fmt::Write;
use tokio::time::{timeout_at, Instant};
use tor_reading::repositories::audience::ReadingEpisodePeriod;

pub(super) async fn page(state: &AudienceState, days: i32, deadline: Instant) -> Response {
    let report = timeout_at(deadline, state.store.reading_episode_report(days))
        .await
        .ok()
        .and_then(Result::ok);
    let title = "Эпизоды чтения и переходы между главами";
    let mut body = format!(
        r#"<section class="section"><div class="container author-width"><h1>{title}</h1>{}"#,
        crate::flow_navigation::links(days)
    );
    body.push_str(r#"<nav aria-label="Длительность периода">"#);
    for period in [1, 7, 30, 90] {
        let current = if days == period {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(
            body,
            r#"<a class="button button--quiet" href="/odmen/audience?days={period}&amp;view=reading_episodes"{current}>{period} дн.</a> "#
        )
        .expect("String");
    }
    body.push_str(
        "</nav><p>Учитываем первые подтверждённые начала и завершения глав. После паузы от 30 минут у той же учётной записи начинается новый эпизод. Если в начале выборки не хватает данных, отмечаем это отдельно.</p>\
         <p>Переход засчитываем, когда сразу после завершения главы читатель начал следующую по текущему опубликованному оглавлению. Между событиями должно пройти меньше 30 минут. Переход относится к периоду начала новой главы.</p>",
    );
    let status = if let Some(report) = report {
        body.push_str(r#"<div class="audience-source-grid">"#);
        section(&mut body, "current", "Текущий период", &report.current);
        section(&mut body, "previous", "Предыдущий период", &report.previous);
        body.push_str("</div>");
        StatusCode::OK
    } else {
        body.push_str(r#"<p role="alert">Сводка временно недоступна. Данные не получены.</p>"#);
        StatusCode::SERVICE_UNAVAILABLE
    };
    body.push_str(
        "<p>Сравниваем только пары событий одной книги с однозначным временем и доступным порядком глав. При изменении оглавления результат может измениться. Гости и повторные чтения уже учтённых глав в выборку не входят.</p>\
         <p>Эти события не показывают длительность чтения. Суммировать эпизоды с браузерными сессиями нельзя.</p></div></section>",
    );
    secure((
        status,
        audience_layout(title, "Подтверждённые события чтения", &body),
    ))
}

fn section(body: &mut String, key: &str, title: &str, period: &ReadingEpisodePeriod) {
    write!(
        body,
        r#"<section class="book-section-card" data-testid="episodes-{key}"><h2>{title}</h2><p>С {}<br>до {}.</p>"#,
        time(&period.from_utc),
        time(&period.until_utc)
    )
    .expect("String");
    if let Some(c) = period.counts {
        write!(
            body,
            r#"<dl>
            <dt>Подтверждённые события</dt><dd data-metric="facts">{}</dd>
            <dt>Начала эпизодов</dt><dd data-metric="starts">{}</dd>
            <dt>События внутри эпизодов</dt><dd data-metric="continued">{}</dd>
            <dt>Неизвестно у границы периода</dt><dd data-metric="unknown">{}</dd>
            </dl>"#,
            c.facts, c.observed_starts, c.continued_facts, c.boundary_unknown
        )
        .expect("String");
        if c.comparable_pairs > 0 {
            write!(
                body,
                r#"<p>Переходов к следующей главе <strong data-metric="next">{}</strong> из {} сопоставимых пар.</p>"#,
                c.next_chapter_starts, c.comparable_pairs
            )
            .expect("String");
        } else {
            body.push_str("<p>Нет сопоставимых пар. Число переходов неизвестно.</p>");
        }
    } else {
        body.push_str("<p>Нет сохранённых событий. Охват неизвестен.</p>");
    }
    body.push_str("</section>");
}
