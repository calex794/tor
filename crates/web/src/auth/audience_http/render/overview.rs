//! Administrator overview: present existing aggregates without combining their clocks.
use crate::pages::escape_html;
use std::fmt::Write;
use tor_reading::services::audience::AudienceReport;
use tor_traffic_behavior::{
    domain::html_health::HtmlHealthReport, services::observed_audience::ObservedAudienceReport,
};

pub(super) fn summary(
    body: &mut String,
    days: i32,
    reading: Option<&AudienceReport>,
    observation: (
        &str,
        Option<&ObservedAudienceReport>,
        Option<&HtmlHealthReport>,
    ),
) {
    let (zone, observed, quality) = observation;
    let counts = reading
        .filter(|report| report.current.available)
        .and_then(|report| report.current.counts.as_ref());
    let views = super::observed::overview_total(observed, quality);
    write!(body, r#"<section class="audience-overview__summary" aria-labelledby="audience-overview-title"><h2 id="audience-overview-title">Основные показатели</h2><p class="audience-overview__period">Период <strong>{days} дн.</strong> · Часовой пояс <strong>{}</strong></p><dl class="audience-overview__metrics">"#, escape_html(zone)).expect("String");
    metric(body, "views", "Сохранённые просмотры HTML", &views);
    for (key, label, value) in [
        (
            "readers",
            "Аккаунты с событиями чтения",
            counts.map(|c| c.unique_readers),
        ),
        (
            "starts",
            "Подтверждённые начала глав",
            counts.map(|c| c.starts),
        ),
        (
            "completions",
            "Подтверждённые завершения глав",
            counts.map(|c| c.completions),
        ),
    ] {
        let value = value.map_or_else(|| "Нет данных".into(), |n| n.to_string());
        metric(body, key, label, &value);
    }
    let quality = match observed {
        Some(report) if super::observed::current_complete(report, quality) => {
            "Все часы зарегистрированных процессов подтверждены."
        }
        Some(_) => "Полнота записи просмотров не подтверждена.",
        None => "Источник просмотров недоступен.",
    };
    write!(body, r##"</dl><p class="audience-overview__note"><a href="#audience-html-quality">Качество данных HTML</a>. <span data-testid="audience-overview-quality">{quality}</span></p><p class="audience-overview__note">Просмотры учитываются за закрытые часы, чтение — до момента расчёта в UTC.</p></section>"##).expect("String");
}

fn metric(body: &mut String, key: &str, label: &str, value: &str) {
    write!(body, r#"<div class="admin-report-metric"><dt>{label}</dt><dd data-overview-metric="{key}">{value}</dd></div>"#).expect("String");
}

pub(super) fn reports(body: &mut String, days: i32, zone: &str) {
    write!(
        body,
        r##"<nav class="audience-overview__reports" aria-labelledby="audience-reports-title">
        <h2 id="audience-reports-title">Подробные отчёты</h2>
        <div class="audience-overview__report-groups">
        <section><h3>Текущие агрегаты</h3>
        <a href="#audience-observed-hours">Просмотры HTML по времени</a>
        <a href="/odmen/audience?days={days}&amp;view=reading_hours&amp;time_zone={}">Подтверждённое чтение по времени</a>
        <a href="/odmen/audience?days={days}&amp;view=reading_episodes">Эпизоды чтения и переходы между главами</a>
        <a data-testid="audience-canonical-link" href="/odmen/audience/reading?days={days}">Подтверждённое чтение по книгам</a>
        <a href="/odmen/audience/continuations">Продолжения — спрос читателей</a>
        <a href="/odmen/audience/books?days={days}&amp;view=quality">Возвраты к книгам и сравнение рекомендаций</a>
        <a href="/odmen/audience/books?days={days}&amp;view=catalog">Статистика всего доступного каталога</a>
        <a href="/odmen/audience/books?days={days}&amp;view=duration">Время чтения по книгам и главам</a>
        <a href="/odmen/audience/commerce?days={days}">Продажи и возвраты по книге</a>
        <a href="/odmen/audience/exposure?days={days}&amp;view=reading-sessions">Сессии и охват текста</a>
        <a href="/odmen/audience/exposure?days={days}">Показы карточек</a>
        <a data-testid="audience-seo-link" href="/odmen/audience/seo?days={days}">SEO — Google и Яндекс</a>
        <a href="/odmen/audience/pages">Публичные страницы</a>
        <a href="/odmen/audience/signals?days={days}">Сигналы</a>
        </section><section><h3>Исторические наблюдения</h3>
        <p>Прежняя выборка с согласием. Новый индивидуальный сбор прекращён.</p>
        <a data-testid="audience-books-link" href="/odmen/audience/books?days={days}">Какие книги замечали и читали</a>
        <a data-testid="audience-groups-link" href="/odmen/audience/groups?days={days}&amp;kind=genres">Жанры и теги</a>
        <a data-testid="audience-visits-link" href="/odmen/audience/visits?days={days}">История наблюдавшихся визитов</a>
        <a data-testid="audience-funnel-link" href="/odmen/audience/funnel?days={days}">История наблюдавшегося пути к чтению</a>
        <a data-testid="audience-returns-link" href="/odmen/audience/returns?days={days}">История наблюдавшихся возвращений</a>
        </section><section><h3>Управление продвижением</h3>
        <a href="/odmen/promotion/editorial">Редакционное продвижение</a>
        <a href="/odmen/recommendations/contextual">Контекстные рекомендации</a>
        </section></div></nav>"##,
        super::evidence::encode(zone)
    )
    .expect("String");
}
