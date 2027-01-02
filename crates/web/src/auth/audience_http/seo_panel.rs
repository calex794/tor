//! S060. The existing FLOW gate and deadline cover every tab, including files.
mod crawlers;
mod indexing;
mod reports;

use super::super::admin_traffic::{dashboard, errors};
use crate::{
    operator_overview::workers,
    pages::{self, admin_shell},
    seo_http::{self, runtime_policy::SeoRuntimePolicy},
    worker_runtime::{self, Worker},
};
use axum::response::Html;
use std::{fmt::Write, time::Instant};
use tor_search::{
    domain::seo_analytics::Provider,
    repositories::{indexnow_diagnostics::IndexNowDiagnostics, seo_monitor::SeoPass},
    PgSearch,
};

const TABS: [(&str, &str); 9] = [
    ("overview", "Обзор"),
    ("indexing", "Индексация"),
    ("indexnow", "IndexNow"),
    ("robots", "Роботы"),
    ("errors", "Ошибки"),
    ("traffic", "Трафик"),
    ("topics", "Тематические страницы"),
    ("performance", "Производительность"),
    ("diagnostics", "Диагностика"),
];

pub(super) fn valid(tab: &str) -> bool {
    TABS.iter().any(|(key, _)| *key == tab)
}

pub(super) fn start(tab: &str, provider: Provider) -> String {
    let mut out = String::from(
        r#"<section class="section"><div class="container seo-panel"><h1>Поисковое продвижение</h1><nav aria-label="Разделы SEO" class="seo-tabs">"#,
    );
    for (key, title) in TABS {
        let active = if key == tab {
            " aria-current=\"page\""
        } else {
            ""
        };
        write!(out, r#"<a data-seo-tab="{key}" href="/odmen/audience/seo?tab={key}&amp;provider={}"{active}>{title}</a>"#, provider.key()).unwrap();
    }
    out.push_str("</nav>");
    out
}

pub(super) fn layout(body: &str) -> Html<String> {
    crate::header_nav::with_verified_header(|| {
        let html = admin_shell::render("/odmen/audience/seo?tab=overview", body);
        pages::layout("Поисковое продвижение", "Закрытая аналитика SEO", &html)
    })
}

fn queue(out: &mut String, value: Option<&IndexNowDiagnostics>) {
    let summary = workers::indexnow::summary(value);
    write!(out, "<h2>Очередь IndexNow</h2><p>{summary}</p>").unwrap();
    if let Some(q) = value {
        if q.last_http_status == Some(429) && q.sender_pause_seconds > 0 {
            out.push_str("<p role=alert>HTTP 429. Действует общая пауза отправителя.</p>");
        }
        if q.sender_pause_seconds > 86_400 {
            out.push_str("<p role=alert>Длительное ограничение отправки. Проверьте ответ провайдера; не сокращайте паузу без подтверждения.</p>");
        }
        if q.pending_capped > 1000 || q.oldest_due_seconds.is_some_and(|s| s >= 3600) {
            out.push_str(
                "<p role=alert>Очередь накопилась. Проверьте отправителя и последний ответ.</p>",
            );
        }
        if matches!(
            q.last_outcome.as_deref(),
            Some("rejected" | "key_unavailable")
        ) {
            out.push_str("<p role=alert>Проверьте доступность ключа и права на домен.</p>");
        }
    }
}

fn runtime(out: &mut String, only_queue: bool) {
    let now = Instant::now();
    let runtime = worker_runtime::snapshot();
    for (worker, name, limit) in [
        (Worker::IndexNow, "Подготовка IndexNow", 90),
        (Worker::IndexNowSender, "Отправка IndexNow", 120),
        (Worker::ChapterSeo, "Подтверждения глав", 90),
        (Worker::SeoAnalytics, "Поисковая аналитика", 360),
    ] {
        if only_queue && !matches!(worker, Worker::IndexNow | Worker::IndexNowSender) {
            continue;
        }
        let row = &runtime[worker as usize];
        let status = workers::status_text(row.status);
        let last = workers::age(now, row.last_cycle);
        write!(out, "<h3>{name}</h3><p>{status}. Последний цикл · {last}. Циклов {} · с продвижением {} · повторов {} · ошибок {} · таймаутов {}.</p>", row.cycles, row.progress, row.retries, row.failures, row.timeouts).unwrap();
        if workers::stale(now, row, limit) || row.consecutive_errors > 0 {
            out.push_str("<p role=alert>Обработчик отстаёт или завершился с ошибкой.</p>");
        }
    }
}

fn funnel(out: &mut String, p: &SeoPass) {
    out.push_str("<h2>Воронка индексации</h2>");
    for (label, n) in [
        ("Опубликованные главы", p.published),
        ("Бесплатные", p.free),
        ("Открыты гостям полностью", p.guest_full),
        ("Соответствуют SEO-политике", p.eligible),
        ("Подтверждена готовность", p.verified),
    ] {
        write!(out, "<div class=seo-stage><span>{label}</span><b>{n}</b>").unwrap();
        if p.published > 0 {
            let percent = n as f64 * 100.0 / p.published as f64;
            write!(out, r#"<span>{percent:.1}%</span><progress aria-label="{label}" value="{n}" max="{}"></progress>"#, p.published).unwrap();
        }
        out.push_str("</div>");
    }
    write!(out, "<p>Основной возрастной уровень, открытые книги. Проход с {} до {} UTC. Поколение {} · ревизия {}.</p>", p.started, p.observed, p.generation, p.revision).unwrap();
    write!(out, "<h3>Причины исключения</h3><p>Платные или с ограничением доступа · {}. Ограничения гостевого чтения · {}. Владелец индексации или редакция · {}. Нет актуального подтверждения · {}.</p>", p.published - p.free, p.free - p.guest_full, p.guest_full - p.eligible, p.eligible - p.verified).unwrap();
    write!(out, "<h3>Книги</h3><p>Всего записей · {}. Прошли проверку для карты книг · {}. Исключено · {}.</p>", p.books, p.book_candidates, p.books - p.book_candidates).unwrap();
    if p.age_seconds > 86400 {
        out.push_str("<p role=alert>Последний полный проход старше суток.</p>");
    }
}

async fn coverage(out: &mut String, search: &PgSearch, provider: Provider, overview: bool) {
    let (passes, diagnostics, errors, evidence, external) = tokio::join!(
        search.seo_passes(),
        search.indexnow_diagnostics(),
        errors::seo(),
        reports::read(provider),
        search.seo_index_observations(provider)
    );
    let configured = seo_http::preparation_generation();
    let rollout = match configured {
        Some(g) => search.seo_rollout(g).await.ok(),
        None => None,
    };
    let rows = passes.as_deref().unwrap_or_default();
    let current = rows.iter().find(|p| p.slot == 1);
    let previous = rows.iter().find(|p| p.slot == 2);
    let q = diagnostics.as_ref().ok();
    if overview {
        let pending = q.map(|v| v.pending_capped);
        out.push_str("<dl class=seo-metrics>");
        for (label, value) in [
            ("Опубликованные главы", current.map(|p| p.published)),
            ("Готовы к индексации", current.map(|p| p.verified)),
            ("В sitemap", evidence.as_ref().map(|e| e.sitemap)),
            ("Проиндексированы", evidence.as_ref().map(|e| e.indexed)),
            ("Очередь IndexNow", pending),
            (
                "Ошибки страниц · 404 за вчера",
                errors.0.and_then(|n| i64::try_from(n).ok()),
            ),
        ] {
            let mut display = value.map_or_else(|| "—".into(), |n| n.to_string());
            if label == "Очередь IndexNow" && pending == Some(1001) {
                display.push('+');
            }
            write!(out, "<div><dt>{label}</dt><dd>{display}</dd></div>").unwrap();
        }
        out.push_str("</dl>");
    }
    if let Some(p) = current {
        funnel(out, p);
        if let Some(old) =
            previous.filter(|o| o.generation == p.generation && o.revision == p.revision)
        {
            write!(
                out,
                "<p>Изменение числа подтверждённых глав с {} UTC · {:+}.</p>",
                old.observed,
                p.verified - old.verified
            )
            .unwrap();
            if p.verified < old.verified {
                out.push_str("<p role=alert>Сократилось число подтверждений. Проверьте ограничения и срок действия.</p>");
            }
        }
        if rollout.is_none_or(|r| r.active != p.generation || r.revision != p.revision) {
            out.push_str("<p role=alert>Совпадение с текущим поколением не подтверждено.</p>");
        }
    } else {
        out.push_str("<h2>Воронка индексации</h2><p>Завершённого измерения нет.</p>");
    }
    if passes.is_err() {
        out.push_str("<p role=alert>Статистика каталога недоступна.</p>");
    }
    if let Some(p) = rows.iter().find(|p| p.slot == 0) {
        write!(
            out,
            "<p>Незавершённый проход с {} UTC. Последний шаг {} UTC.</p>",
            p.started, p.observed
        )
        .unwrap();
    }
    if let Some(r) = rollout {
        write!(
            out,
            "<p>Активное поколение {} · готовится {} · ревизия {}.</p>",
            r.active, r.configured, r.revision
        )
        .unwrap();
        if let Some(old) = r.previous {
            write!(out, "<p>Предыдущее поколение · {old}.</p>").unwrap();
        }
    }
    reports::coverage(out, evidence.as_ref(), provider);
    indexing::render(out, provider, external);
    queue(out, q);
    out.push_str(&errors.1);
    let worker = worker_runtime::snapshot()[Worker::ChapterSeo as usize];
    if workers::stale(Instant::now(), &worker, 90) || worker.consecutive_errors > 0 {
        out.push_str("<p role=alert>Проверьте обработчик подтверждений глав в диагностике.</p>");
    }
}

pub(super) async fn page(
    tab: &str,
    search: &PgSearch,
    provider: Provider,
    csrf: &str,
) -> Html<String> {
    let mut out = start(tab, provider);
    match tab {
        "overview" | "indexing" => coverage(&mut out, search, provider, tab == "overview").await,
        "robots" => {
            crawlers::render(&mut out).await;
            out.push_str("<h2>Заявленные агенты EDGE</h2><p>Отдельные агрегаты по User-Agent, не складываются с DNS-наблюдением.</p>");
            out.push_str(
                &dashboard::crawlers()
                    .await
                    .unwrap_or_else(|| "<p>Нет полного свежего отчёта EDGE.</p>".into()),
            );
            out.push_str(r#"<a href="/odmen/security/traffic?view=vps">Статусы HTTP и нагрузка всего VPS</a>"#);
        }
        "errors" => {
            out.push_str("<h2>Ошибки страниц</h2>");
            let (n, html) = errors::seo().await;
            if n.is_none() {
                out.push_str("<p>Нет полных данных 404 за вчера.</p>");
            }
            out.push_str(&html);
            out.push_str(r#"<p><a href="/odmen/security/traffic?view=errors">Страницы, источники ссылок и повторные проверки</a></p><a href="/odmen/audience/pages">Доступность публичных страниц</a>"#);
        }
        "performance" => reports::performance(&mut out).await,
        "diagnostics" | "indexnow" => {
            let only_queue = tab == "indexnow";
            if !only_queue {
                out.push_str("<h2>Диагностика</h2>");
                if let Ok(p) = SeoRuntimePolicy::from_environment(false) {
                    let flag = |v| if v { "вкл." } else { "выкл." };
                    write!(
                        out,
                        "<p>Режим публикации книг · {} Глав · {} Подготовка · {} Темы · {}</p>",
                        flag(p.books),
                        flag(p.chapters),
                        flag(p.preparation),
                        flag(seo_http::catalog_topic_origin().is_some())
                    )
                    .unwrap();
                } else {
                    out.push_str("<p role=alert>Ошибка конфигурации SEO.</p>");
                }
            }
            let diagnostics = search.indexnow_diagnostics().await.ok();
            queue(&mut out, diagnostics.as_ref());
            if only_queue && diagnostics.is_some() {
                let token = pages::escape_html(csrf);
                write!(out, r#"<form method="post" action="/odmen/audience/seo/refresh"><input type="hidden" name="csrf_token" value="{token}"><button class="button" name="action" value="pause_indexnow">Приостановить отправку на час</button></form><p>Более долгая пауза сохраняется. Текущая зарезервированная партия может завершиться; новые партии будут ожидать окончания паузы.</p>"#).unwrap();
            }
            out.push_str("<p>Локальные наблюдения с запуска процесса. Отправка требует отдельного допуска. Повторы и паузы выполняются автоматически.</p>");
            runtime(&mut out, only_queue);
        }
        _ => unreachable!(),
    }
    out.push_str("</div></section>");
    layout(&out)
}
