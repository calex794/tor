//! Only the bounded dashboard export is readable here; no log or CLI access.
pub(super) mod bans;
pub(super) mod history;
use super::navigation::View;
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write, fs::File, io::Read, path::Path};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const ROOT: &str = "/var/lib/tor-security-dashboard/public";
const BASE: &str = "/odmen/security/traffic";
const LIMIT: u64 = 256 * 1024;
const PERIODS: [(&str, u64, u64, &str); 4] = [
    ("15min", 900, 1800, "15 минут"),
    ("hourly", 3600, 1800, "1 час"),
    ("daily", 86400, 5400, "24 часа"),
    ("weekly", 604800, 25200, "7 суток"),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    key: String,
    requests: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Groups {
    rows: Vec<Row>,
    omitted_requests: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    version: u8,
    from: u64,
    to: u64,
    matched: bool,
    partial: bool,
    requests: u64,
    edge_requests: u64,
    monitoring: u64,
    local: u64,
    external: u64,
    edge_external: u64,
    blocked: u64,
    upstream: u64,
    forwarded_denials: u64,
    signals: u64,
    dry_run: u64,
    sources: Option<u64>,
    peak_rpm: u64,
    p95_ms: Option<u64>,
    statuses: BTreeMap<String, u64>,
    classes: Groups,
    #[serde(default)]
    crawler_costs: BTreeMap<String, [u64; 3]>,
    activity: Groups,
    networks: Groups,
    countries: Groups,
    asns: Groups,
    invalid_security: u64,
    invalid_edge: u64,
    empty_security: u64,
    empty_edge: u64,
    geo: String,
    geo_epoch: Option<u64>,
    complete_sources: u64,
    incomplete_sources: u64,
    max_source_rpm: Option<u64>,
    burst_sources: u64,
    probe_windows: u64,
}

fn load(path: &Path) -> Option<Report> {
    if path.canonicalize().ok()? != path || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > LIMIT {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn date(ts: u64) -> String {
    i64::try_from(ts)
        .ok()
        .and_then(|v| OffsetDateTime::from_unix_timestamp(v).ok())
        .and_then(|v| v.format(&Rfc3339).ok())
        .unwrap_or_else(|| "—".into())
}

fn fixed(key: &str) -> Option<&'static str> {
    Some(match key {
        "monitoring" => "Мониторинг TOR",
        "local_peer" => "Локальная диагностика",
        "crawler_claimed" => "Заявленные краулеры",
        "ai_crawler_claimed" => "Заявленные ИИ-агенты",
        "scanner_candidate" => "Кандидаты в сканеры",
        "unmatched" => "Неизвестные запрещённые",
        "allowed_other" => "Прочие разрешённые",
        "READER" => "Читатель",
        "CRAWLER" => "Краулер",
        "SCANNER" => "Сканеры",
        "SCANNER_CANDIDATE" => "Кандидаты в сканеры",
        "ERROR_HEAVY" => "Много ошибок",
        "BURST" => "Всплеск",
        "AUTOMATION" => "Автоматизация",
        "ISP" => "Провайдер",
        "HOSTING" => "Хостинг",
        "MIXED" => "Смешанная сеть",
        "ORGANIZATION" => "Организация",
        "UNKNOWN" => "Неизвестно",
        "OTHER" => "Прочие",
        _ => return None,
    })
}

fn country(key: &str) -> bool {
    key == "UNKNOWN" || (key.len() == 2 && key.bytes().all(|b| b.is_ascii_uppercase()))
}

fn asn(key: &str) -> bool {
    matches!(key, "UNKNOWN" | "OTHER")
        || key.strip_prefix("AS").is_some_and(|n| {
            !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u32>().is_ok()
        })
}

fn groups(
    out: &mut String,
    title: &str,
    data: &Groups,
    limit: usize,
    total: u64,
    allowed: impl Fn(&str) -> bool,
) -> Option<()> {
    if data.rows.len() > limit {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut count = data.omitted_requests;
    write!(
        out,
        "<section class=\"book-section-card\"><h2>{title}</h2><table><tbody>"
    )
    .ok()?;
    for row in &data.rows {
        if !allowed(&row.key) || !seen.insert(&row.key) {
            return None;
        }
        count = count.checked_add(row.requests)?;
        let label = fixed(&row.key).map_or(row.key.as_str(), |label| label);
        let share = if total == 0 {
            "—".into()
        } else {
            format!("{:.1}%", row.requests as f64 * 100.0 / total as f64)
        };
        write!(
            out,
            "<tr><th scope=\"row\">{label}</th><td>{}</td><td>{share}</td></tr>",
            row.requests
        )
        .ok()?;
    }
    if count != total {
        return None;
    }
    if data.omitted_requests > 0 {
        write!(
            out,
            "<tr><th>За пределами рейтинга</th><td>{}</td><td>—</td></tr>",
            data.omitted_requests
        )
        .ok()?;
    }
    out.push_str("</tbody></table></section>");
    Some(())
}

fn opt(value: Option<u64>) -> String {
    value.map_or_else(|| "Нет данных".into(), |v| v.to_string())
}

fn metrics(out: &mut String, title: &str, rows: &[(&str, String)]) -> Option<()> {
    write!(
        out,
        "<section class=\"book-section-card\"><h2>{title}</h2><dl class=\"admin-report-metrics\">"
    )
    .ok()?;
    for (label, value) in rows {
        write!(
            out,
            "<div class=\"admin-report-metric\"><dt>{label}</dt><dd>{value}</dd></div>"
        )
        .ok()?;
    }
    out.push_str("</dl></section>");
    Some(())
}

fn render(r: &Report, length: u64, stale: u64, now: u64) -> Option<String> {
    render_view(r, length, stale, now, View::LegacyVps)
}

fn render_view(r: &Report, length: u64, stale: u64, now: u64, view: View) -> Option<String> {
    if r.version != 1
        || r.to > now
        || r.to.checked_sub(r.from)? != length
        || r.requests.checked_sub(r.monitoring)?.checked_sub(r.local)? != r.external
        || r.edge_external > r.edge_requests
        || r.blocked.checked_add(r.upstream)? > r.edge_requests
        || r.forwarded_denials > r.upstream
        || r.signals > r.upstream
        || r.dry_run > r.signals
        || (r.matched && r.requests != r.edge_requests)
        || (!r.matched && !r.partial)
    {
        return None;
    }
    let mut status_total = 0u64;
    let mut errors = 0u64;
    let mut status_rows = Vec::new();
    for (key, count) in &r.statuses {
        if key.len() != 3 || !key.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let code = key.parse::<u16>().ok()?;
        if !(100..=599).contains(&code) {
            return None;
        }
        status_total = status_total.checked_add(*count)?;
        if code >= 500 {
            errors = errors.checked_add(*count)?;
        }
        status_rows.push((key.as_str(), count.to_string()));
    }
    if status_total != r.requests {
        return None;
    }
    let mut out = String::new();
    write!(
        out,
        "<p>Окно UTC: {} — {}. Возраст данных: {} мин.</p>",
        date(r.from),
        date(r.to),
        (now - r.to) / 60
    )
    .ok()?;
    if now - r.to > stale {
        out.push_str("<p role=\"alert\">Отчёт устарел. Показаны последние доступные данные.</p>");
    }
    if r.partial {
        out.push_str("<p role=\"alert\">Неполные наблюдения или расхождение журналов. Суммы не объединяются.</p>");
    }
    if r.forwarded_denials > 0 {
        out.push_str("<p role=\"alert\">Обнаружены запреты EDGE со следами upstream. Требуется проверка.</p>");
    }
    let mut header = std::mem::take(&mut out);
    metrics(
        &mut out,
        "Обзор VPS",
        &[
            ("Запросы SECURITY", r.requests.to_string()),
            ("Внешний профильный трафик", r.external.to_string()),
            ("Мониторинг TOR", r.monitoring.to_string()),
            ("Локальная диагностика", r.local.to_string()),
            ("Уникальные источники IP", opt(r.sources)),
            ("Пик запросов в минуту", r.peak_rpm.to_string()),
            ("P95, мс", opt(r.p95_ms)),
            ("Ответы 5xx", errors.to_string()),
        ],
    )?;
    metrics(
        &mut out,
        "Периметр EDGE (отдельный журнал)",
        &[
            ("Запросы EDGE", r.edge_requests.to_string()),
            ("Внешний трафик EDGE", r.edge_external.to_string()),
            ("Отсечено периметром", r.blocked.to_string()),
            ("Со следами upstream", r.upstream.to_string()),
            (
                "Запреты со следами upstream",
                r.forwarded_denials.to_string(),
            ),
            ("Сигналы для проверки", r.signals.to_string()),
            ("Dry-run", r.dry_run.to_string()),
        ],
    )?;
    let overview = std::mem::take(&mut out);
    metrics(&mut out, "HTTP-статусы SECURITY", &status_rows)?;
    let traffic = std::mem::take(&mut out);
    groups(
        &mut out,
        "Классификация EDGE",
        &r.classes,
        7,
        r.edge_requests,
        |k| {
            matches!(
                k,
                "monitoring"
                    | "local_peer"
                    | "crawler_claimed"
                    | "ai_crawler_claimed"
                    | "scanner_candidate"
                    | "unmatched"
                    | "allowed_other"
            )
        },
    )?;
    groups(
        &mut out,
        "Поведение источников SECURITY",
        &r.activity,
        8,
        r.external,
        |k| {
            matches!(
                k,
                "READER"
                    | "CRAWLER"
                    | "SCANNER"
                    | "SCANNER_CANDIDATE"
                    | "ERROR_HEAVY"
                    | "BURST"
                    | "AUTOMATION"
                    | "UNKNOWN"
            )
        },
    )?;
    let bots = std::mem::take(&mut out);
    groups(
        &mut out,
        "Типы сетей",
        &r.networks,
        5,
        r.external,
        |k| matches!(k, "ISP" | "HOSTING" | "MIXED" | "ORGANIZATION" | "UNKNOWN"),
    )?;
    groups(&mut out, "Страны", &r.countries, 250, r.external, country)?;
    groups(
        &mut out,
        "ASN (20 наиболее активных)",
        &r.asns,
        20,
        r.external,
        asn,
    )?;
    let geography = std::mem::take(&mut out);
    let geo = match r.geo.as_str() {
        "available" => "Доступна",
        "previous" => "Резервная база",
        "unavailable" => "Недоступна",
        _ => return None,
    };
    metrics(
        &mut out,
        "Диагностика",
        &[
            (
                "Сверка наблюдаемых агрегатов",
                if r.matched {
                    "Совпадают"
                } else {
                    "Различаются"
                }
                .into(),
            ),
            (
                "Повреждённые записи SECURITY",
                r.invalid_security.to_string(),
            ),
            ("Повреждённые записи EDGE", r.invalid_edge.to_string()),
            (
                "Пустые полные минуты SECURITY",
                r.empty_security.to_string(),
            ),
            ("Пустые полные минуты EDGE", r.empty_edge.to_string()),
            ("GeoIP", geo.into()),
            (
                "Дата сборки GeoIP, UTC",
                r.geo_epoch.map_or_else(|| "Нет данных".into(), date),
            ),
            ("Полные профили", r.complete_sources.to_string()),
            ("Неполные профили", r.incomplete_sources.to_string()),
            ("Пик одного наблюдаемого источника", opt(r.max_source_rpm)),
            ("Источники со всплесками", r.burst_sources.to_string()),
            ("Окна с совпадениями проб", r.probe_windows.to_string()),
        ],
    )?;
    let diagnostics = std::mem::take(&mut out);
    // Validate every group before returning any view. A hidden corrupt group
    // must not turn a rejected report into a valid partial presentation.
    let sections: &[&str] = match view {
        View::Overview => &[&overview],
        View::Traffic => &[&overview, &traffic],
        View::Bots => &[&bots],
        View::Geography => &[&geography],
        View::Diagnostics => &[&diagnostics],
        View::LegacyVps => &[&overview, &traffic, &bots, &geography, &diagnostics],
        _ => return None,
    };
    for section in sections {
        header.push_str(section);
    }
    header.push_str("<p>Совпадение агрегатов не доказывает полноту. Пустая минута может означать отсутствие запросов. Заявленные роботы не верифицированы; категории поведения описывают источники, а не число атак. SECURITY и EDGE пересекаются и не суммируются. Исторический локальный трафик может остаться в профильном трафике.</p>");
    Some(header)
}

fn compact(r: &Report, now: u64) -> Option<String> {
    // Reuse the complete validation of the detailed report, including groups.
    render(r, 86400, 5400, now)?;
    let mut out = String::new();
    let errors = r
        .statuses
        .iter()
        .filter(|(key, _)| key.starts_with('5'))
        .try_fold(0u64, |sum, (_, n)| sum.checked_add(*n))?;
    metrics(
        &mut out,
        "Безопасность VPS за 24 часа",
        &[
            ("Внешний профильный трафик", r.external.to_string()),
            ("Отсечено EDGE", r.blocked.to_string()),
            ("Сигналы для проверки", r.signals.to_string()),
            ("Ответы 5xx", errors.to_string()),
        ],
    )?;
    write!(
        out,
        "<p>Последнее окно UTC: {} — {}. Возраст данных: {} мин.</p>",
        date(r.from),
        date(r.to),
        (now - r.to) / 60
    )
    .ok()?;
    if now - r.to > 5400 {
        out.push_str("<p role=\"alert\">Суточный отчёт устарел.</p>");
    }
    if r.partial {
        out.push_str("<p role=\"alert\">Неполное наблюдение или расхождение журналов.</p>");
    }
    if r.forwarded_denials > 0 {
        write!(
            out,
            "<p role=\"alert\">Запреты EDGE со следами upstream: {}.</p>",
            r.forwarded_denials
        )
        .ok()?;
    }
    Some(out)
}

pub(super) async fn overview() -> String {
    let traffic = tokio::task::spawn_blocking(|| {
        let now = OffsetDateTime::now_utc().unix_timestamp().try_into().ok()?;
        let report = load(&Path::new(ROOT).join("daily.json"))?;
        compact(&report, now)
    });
    let (traffic, bans) = tokio::join!(traffic, bans::landing());
    let mut out = String::from(
        "<section class=\"admin-dashboard-attention\" data-testid=\"admin-vps-overview\">",
    );
    out.push_str(
        traffic
            .ok()
            .flatten()
            .as_deref()
            .unwrap_or("<p>Нет доступной суточной статистики VPS. Активность неизвестна.</p>"),
    );
    out.push_str(&bans);
    out.push_str("<p><a href=\"/odmen/security/traffic?view=vps\">Подробнее о безопасности VPS</a></p></section>");
    out
}

pub(super) fn selected(query: &str) -> usize {
    let period = query.split('&').find_map(|p| p.strip_prefix("period="));
    PERIODS
        .iter()
        .position(|p| Some(p.0) == period)
        .unwrap_or(2)
}

pub(super) fn period_key(index: usize) -> &'static str {
    PERIODS[index].0
}

pub(super) async fn page(index: usize, view: View) -> String {
    let (period, length, stale, _) = PERIODS[index];
    let mut out = format!("<h2>{}</h2><nav aria-label=\"Период\">", view.heading());
    for (key, _, _, label) in PERIODS {
        let current = if key == period {
            " aria-current=\"page\""
        } else {
            ""
        };
        let view_key = view.key();
        let _ = write!(
            out,
            "<a href=\"{BASE}?view={view_key}&amp;period={key}\"{current}>{label}</a> ",
        );
    }
    out.push_str("</nav>");
    let body = tokio::task::spawn_blocking(move || {
        let report = load(&Path::new(ROOT).join(format!("{period}.json")))?;
        let now = OffsetDateTime::now_utc().unix_timestamp().try_into().ok()?;
        render_view(&report, length, stale, now, view)
    })
    .await
    .ok()
    .flatten();
    out.push_str(body.as_deref().unwrap_or(
        "<p>Нет доступного отчёта VPS. Это не означает отсутствие запросов или атак.</p>",
    ));
    if matches!(view, View::Overview | View::LegacyVps) {
        out.push_str(&bans::summary().await);
    }
    out
}

pub(in crate::auth) async fn crawlers() -> Option<String> {
    tokio::task::spawn_blocking(|| {
        let now = OffsetDateTime::now_utc().unix_timestamp().try_into().ok()?;
        let r = load(&Path::new(ROOT).join("daily.json"))?;
        render(&r, 86400, 5400, now)?;
        if r.partial || now - r.to > 5400 {
            return None;
        }
        let mut out = format!("<p>Окно UTC {} — {}.</p>", date(r.from), date(r.to));
        if !r.classes.rows.iter().any(|r| r.key == "crawler_claimed") {
            out.push_str("<p>Запросов с меткой поискового краулера в отчёте нет.</p>");
        }
        for row in &r.classes.rows {
            if matches!(row.key.as_str(), "crawler_claimed" | "ai_crawler_claimed") {
                let n = row.requests;
                let label = fixed(&row.key)?;
                write!(
                    out,
                    "<p>{label} · {n} запросов за сутки, {:.2} в час.</p>",
                    n as f64 / 24.0
                )
                .ok()?;
                if let Some([bytes, errors, upstream]) = r.crawler_costs.get(&row.key)
                    && *errors <= n
                    && *upstream <= n
                {
                    write!(out, "<p>Получено байт · {bytes}. Запросов к приложению · {upstream}. Ответов 5xx · {errors}.</p>").ok()?;
                }
                if r.edge_requests > 0 {
                    write!(
                        out,
                        "<p>Доля запросов EDGE · {:.2}%</p>",
                        n as f64 * 100.0 / r.edge_requests as f64
                    )
                    .ok()?;
                }
            }
        }
        Some(out)
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod sections_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn periods_are_fixed() {
        assert_eq!(selected("period=../../secret"), 2);
        assert_eq!(selected("view=vps&period=weekly"), 3);
    }

    #[test]
    fn rejects_unknown_group_keys() {
        let group = Groups {
            rows: vec![Row {
                key: "<script>".into(),
                requests: 1,
            }],
            omitted_requests: 0,
        };
        assert!(groups(&mut String::new(), "Страны", &group, 250, 1, country).is_none());
    }
}
