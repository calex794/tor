//! Administrator overview: present existing aggregates without combining their clocks.
use std::fmt::Write;
use tor_reading::services::audience::AudienceReport;
use tor_traffic_behavior::{
    domain::html_health::HtmlHealthReport,
    services::observed_audience::ObservedAudienceReport,
};

pub(super) fn summary(
    body: &mut String,
    reading: Option<&AudienceReport>,
    observed: Option<&ObservedAudienceReport>,
    quality: Option<&HtmlHealthReport>,
) {
    let counts = reading
        .filter(|report| report.current.available)
        .and_then(|report| report.current.counts.as_ref());
    let views = super::observed::overview_total(observed, quality);
    body.push_str(r#"<section class="audience-overview__summary" aria-labelledby="audience-overview-title"><h2 id="audience-overview-title">Основные показатели</h2><dl class="audience-overview__metrics">"#);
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
    body.push_str(r#"</dl><p class="audience-overview__note">Просмотры — сохранённые ответы публичных HTML-страниц за закрытые часы, сбор может быть неполным. Чтение — подтверждённые события до момента расчёта в UTC. Это разные интервалы и разные единицы измерения; не число посетителей и не конверсия.</p></section>"#);
}

fn metric(body: &mut String, key: &str, label: &str, value: &str) {
    write!(body, r#"<div class="admin-report-metric"><dt>{label}</dt><dd data-overview-metric="{key}">{value}</dd></div>"#).expect("String");
}

pub(super) fn reports(body: &mut String, days: i32) {
    write!(
        body,
        r#"<nav class="audience-overview__reports" aria-labelledby="audience-reports-title">
        <h2 id="audience-reports-title">Подробные отчёты</h2>
        <div class="audience-overview__report-groups">
        <section><h3>Текущие агрегаты</h3>
        <a href="/odmen/audience?days={days}">Аудитория и часы</a>
        <a data-testid="audience-canonical-link" href="/odmen/audience/reading?days={days}">Подтверждённое чтение по книгам</a>
        <a href="/odmen/audience/continuations">Продолжения — спрос читателей</a>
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
        </section></div></nav>"#
    )
    .expect("String");
}
