//! Administrator only. The existing exposure route authenticates before selection.
use super::{report::secure, Runtime};
use crate::pages::admin_shell::audience_layout;
use axum::{http::StatusCode, response::Response};
use std::fmt::Write;
use tokio::time::{timeout_at, Instant};
use tor_reading::repositories::audience::PgAudience;
use tor_recommendations::{domain::exposure::ExposureError, repositories::exposure::PgFlowEngine};

pub(super) async fn page(
    state: &Runtime,
    days: i32,
    book: Option<i64>,
    deadline: Instant,
) -> Response {
    let Some(_permit) = crate::flow_navigation::admit() else {
        return secure(StatusCode::SERVICE_UNAVAILABLE);
    };
    let store = state
        .compact
        .as_ref()
        .map(|collector| collector.store())
        .unwrap_or_else(|| PgFlowEngine::new(state.accounts.pool().clone()));
    let mut body = String::from(
        r#"<section class="section"><div class="container audience-books-width"><p class="eyebrow">Администратору сайта</p><h1>Охват карточек по аккаунтам</h1>"#,
    );
    body.push_str(&crate::flow_navigation::links(days));
    let suffix = if let Some(id) = book {
        write!(body,r#"<h2>Книга <a href="/books/{id}">№ {id}</a></h2><p><a href="/odmen/audience/exposure?view=account-reach&amp;days={days}">Охват по сайту</a></p>"#).expect("String");
        format!("&amp;book={id}")
    } else {
        body.push_str("<h2>Все карточки сайта</h2>");
        String::new()
    };
    for period in [1, 7, 30, 90] {
        let current = if period == days {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(body,r#"<a class="button button--quiet"{current} href="/odmen/audience/exposure?view=account-reach&amp;days={period}{suffix}">{period} дн.</a> "#).expect("String");
    }
    let report = match timeout_at(deadline, store.account_reach_report(days, book)).await {
        Ok(Ok(report)) => report,
        Ok(Err(ExposureError::Missing)) => return secure(StatusCode::NOT_FOUND),
        _ => return secure((StatusCode::SERVICE_UNAVAILABLE, "Отчёт временно недоступен")),
    };
    let status = if report.enabled && state.queue_snapshot().ready {
        "включён"
    } else {
        "выключен или приостановлен"
    };
    write!(body,r#"<section class="book-section-card" data-testid="account-reach"><p>FLOW Compact · {days} календарных дней UTC, включая сегодняшний неполный день. Сбор охвата {status}. Учитываются только подтверждённые просмотры карточек. Посещения сайта и чтение считаются отдельно.</p><dl><dt>Отображения карточек</dt><dd>{}</dd><dt>Подтверждённые просмотры</dt><dd>{}</dd><dt>Переходы</dt><dd>{}</dd></dl>"#,report.rendered,report.views,report.clicks).expect("String");
    if let (Some(accounts), Some(covered)) = (report.accounts, report.covered) {
        let frequency = covered as f64 / accounts;
        let coverage = 100.0 * covered as f64 / report.views as f64;
        write!(body,r#"<dl><dt>Уникальные аккаунты с просмотром</dt><dd>≈ {accounts:.0}</dd><dt>Просмотры с подтверждённой привязкой</dt><dd>{covered} из {} ({coverage:.1} %)</dd><dt>Просмотров на учтённый аккаунт</dt><dd>≈ {frequency:.2}</dd></dl><p>Оценка HyperLogLog p8 v1. Типичная относительная стандартная ошибка около 6,5 %. Повторные просмотры входят в частоту. Гости и просмотры без подтверждённого аккаунта в оценку охвата не входят.</p>"#,report.views).expect("String");
    } else if report.incompatible {
        body.push_str("<p role=\"alert\">Охват неизвестен. Данные повреждены или версии агрегатов несовместимы.</p>");
    } else {
        body.push_str("<p data-testid=\"reach-unknown\">Охват неизвестен. Нет подходящих данных или выборка слишком мала.</p>");
    }
    if report.days_available < i64::from(days) {
        write!(body,"<p>Покрытие ограничено сроком хранения или аннулированием данных. В доступное окно входит дней — {} из {days}.</p>",report.days_available).expect("String");
    }
    body.push_str("</section>");
    if let Some(id) = book {
        body.push_str("<section class=\"book-section-card\"><h2>Подтверждённое чтение</h2><p>События чтения учитываются независимо от просмотров карточки.</p>");
        let source = PgAudience::new(state.accounts.pool().clone());
        if let Ok(Ok(Some((readers, starts, ends)))) = timeout_at(
            deadline,
            source.calendar_book_counts(days, report.until_epoch, id, report.min_accounts),
        )
        .await
        {
            write!(body,"<p>Уникальных аккаунтов с началом или завершением главы — {readers}. Начато глав — {starts}, завершено — {ends}.</p>").expect("String");
            if let Some(slots) = report.active_slots {
                write!(
                    body,
                    "<p>Активное время по сессиям FLOW — {} мин {} с.</p>",
                    slots / 2,
                    slots % 2 * 30
                )
                .expect("String");
            } else {
                body.push_str("<p>Время чтения пока неизвестно.</p>");
            }
        } else {
            body.push_str("<p>Недостаточно подтверждённых данных для публикации итогов.</p>");
        }
        body.push_str("</section>");
    }
    let lag = report
        .lag_seconds
        .map_or_else(|| "—".into(), |n| format!("{n} с"));
    let updated = report
        .last_update
        .and_then(|t| time::OffsetDateTime::from_unix_timestamp(t).ok())
        .map_or_else(
            || "—".into(),
            |t| format!("{} {:02}:{:02} UTC", t.date(), t.hour(), t.minute()),
        );
    write!(body,r#"<section class="book-section-card"><h2>Состояние обработки</h2><p>Последнее обновление охвата в выбранном окне — {updated}.</p><p>По всему сайту в очереди FLOW — {}. Возраст старейшей страницы в очереди — {lag}. Ошибок FLOW с запуска — {}. Агрегаты охвата и индексы занимают {} байт.</p></section></div></section>"#,report.pending,state.queue_snapshot().failed,report.bytes).expect("String");
    secure(audience_layout(
        "Охват карточек",
        "Учтённые аккаунты и просмотры",
        &body,
    ))
}
