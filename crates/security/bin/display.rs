use super::Result;
use std::io::{self, Write};
use tor_security::services::{
    intelligence::{percent, IntelligenceReport},
    report::EdgeReport,
    window::Summary,
};

fn share(n: u64, d: u64) -> String {
    percent(n, d).map_or_else(|| "—".into(), |x| format!("{x:.2}%"))
}
fn common(w: &mut impl Write, s: &Summary) -> io::Result<()> {
    writeln!(
        w,
        "За {} мин. учтено {} запросов. Пропущено повреждённых строк {}. Вне окна {}.",
        s.minutes, s.requests, s.invalid_lines, s.outside_window
    )?;
    let c = &s.coverage;
    writeln!(
        w,
        "Окно UTC: {} — {}; файлов: {}; пустых полных минут: {}.",
        c.from_utc,
        c.to_utc,
        c.input_files,
        c.empty_full_minutes_utc.len()
    )?;
    if !c.observed_before_start || c.input_truncated_by_report || s.invalid_lines > 0 {
        writeln!(w, "Внимание: полнота входных данных не подтверждена.")?;
    }
    writeln!(w, "Пустые минуты могут означать отсутствие запросов.")?;
    writeln!(w, "HTTP {:?}\nМаршруты {:?}", s.statuses, s.route_groups)
}
fn print(text: impl FnOnce(&mut io::StdoutLock<'_>) -> io::Result<()>, warn: bool) -> Result<bool> {
    let mut writer = io::stdout().lock();
    text(&mut writer)
        .and_then(|_| writer.flush())
        .map_err(|_| "TOR_SECURITY_WRITE_FAILED")?;
    Ok(warn)
}
fn report_body(w: &mut impl Write, r: &IntelligenceReport) -> io::Result<()> {
    let d = &r.breakdown;
    writeln!(
        w,
        "Нагрузка: пик {} запр./мин.; P95 {} мс.",
        r.summary.peak_rpm(),
        r.request_time
            .as_ref()
            .and_then(|t| t.p95_ms)
            .map_or_else(|| "—".into(), |n| n.to_string())
    )?;
    writeln!(
        w,
        "Мониторинг: {}; локальные диагностики: {}; прочие: {}.",
        r.monitoring_requests, r.local_peer_requests, r.profile_requests
    )?;
    writeln!(
        w,
        "IPinfo Lite (https://ipinfo.io) · {}",
        r.db_epoch
            .map_or_else(|| "база недоступна".into(), |x| format!("build_epoch {x}"))
    )?;
    if r.geo_state == "previous" {
        writeln!(w, "Загружена резервная версия базы.")?;
    }
    writeln!(
        w,
        "IP прочего трафика: {}. Источников с профилем: {}; запросов сверх лимита: {}.",
        r.distinct_sources
            .map_or_else(|| "неизвестно".into(), |n| n.to_string()),
        r.tracked_sources,
        r.untracked_source_requests
    )?;
    let rate = &r.source_rate;
    writeln!(
        w,
        "Поминутный профиль: полный {}/{}; неполных {}; пик одного источника {} запр./мин.; всплесков (IP) {}.",
        rate.complete_sources,
        r.tracked_sources,
        rate.incomplete_sources,
        rate.max_observed_source_rpm
            .map_or_else(|| "—".into(), |n| n.to_string()),
        rate.burst_sources
    )?;
    if rate.incomplete_sources > 0 || r.untracked_source_requests > 0 {
        writeln!(w, "Внимание: пик источников рассчитан по неполной выборке.")?;
    }
    let probes = &r.distributed_probes;
    writeln!(
        w,
        "Совпадения проб: {} окон по {} мин.; пик наблюдаемых IP {}; пик проб {}; неполных окон {}.",
        probes.signal_windows,
        probes.window_minutes,
        probes.max_observed_sources_in_window,
        probes.max_trap_hits_in_window,
        probes.incomplete_windows
    )?;
    for window in probes.top_windows.iter().take(5) {
        writeln!(
            w,
            "  {}: проб {}, IP {}{}, известных ASN {}.",
            window.start_utc,
            window.trap_hits,
            window.observed_sources,
            if window.distinct_source_count_complete {
                ""
            } else {
                "+"
            },
            window.known_asns
        )?;
    }
    if probes.signal_windows > 5 {
        writeln!(w, "  Остальные окна: {}.", probes.signal_windows - 5)?;
    }
    writeln!(w, "Совпадение проб по времени не доказывает координацию.")?;
    let mut countries: Vec<_> = d.by_country.iter().map(|(k, g)| (k, g.requests)).collect();
    countries.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for (country, requests) in countries.into_iter().take(10) {
        writeln!(
            w,
            "{country}  {requests}  {}",
            share(requests, r.profile_requests)
        )?;
    }
    for key in &d.top_asns {
        let item = &d.by_asn[key].totals;
        writeln!(
            w,
            "{}  {}  IP {}  404 {}  ловушки {}  запросы от источников: сканеры {} / кандидаты {} / много 404 {}  пик IP {}  всплесков (IP) {}",
            key,
            item.requests,
            item.tracked_sources,
            item.http_404,
            item.trap_hits,
            item.scanner_source_requests,
            item.scanner_candidate_source_requests,
            item.error_heavy_source_requests,
            item.max_observed_source_rpm
                .map_or_else(|| "—".into(), |n| n.to_string()),
            item.burst_sources
        )?;
    }
    for (network, g) in &d.by_network {
        writeln!(
            w,
            "Сеть (оценка) {network:?}  {}  {}",
            g.requests,
            share(g.requests, r.profile_requests)
        )?;
    }
    for (activity, g) in &d.by_activity {
        writeln!(
            w,
            "Поведение {activity:?}  {}  {}",
            g.requests,
            share(g.requests, r.profile_requests)
        )?;
    }
    writeln!(
        w,
        "Категории поведения относятся к источникам, не к отдельным атакам."
    )?;
    writeln!(
        w,
        "Доля запросов от возможных сканеров (без кандидатов) {}",
        d.scanner_source_request_percent
            .map_or_else(|| "—".into(), |x| format!("{x:.2}%"))
    )
}
pub fn report(r: &IntelligenceReport, warn: bool) -> Result<bool> {
    print(
        |w| {
            common(w, &r.summary)?;
            report_body(w, r)
        },
        warn,
    )
}

fn class_requests(r: &EdgeReport, class: &str) -> u64 {
    r.classes.get(class).map_or(0, |g| g.requests)
}

pub fn combined(r: &IntelligenceReport, edge: &EdgeReport, warn: bool) -> Result<bool> {
    let matched = r.summary.observed_counts_match(&edge.summary)
        && r.monitoring_requests == class_requests(edge, "monitoring")
        && r.local_peer_requests == class_requests(edge, "local_peer");
    let warn = warn || !matched || edge.summary.invalid_lines > 0 || edge.forwarded_denials > 0;
    print(
        |w| {
            writeln!(w, "SECURITY — основная сводка")?;
            common(w, &r.summary)?;
            report_body(w, r)?;
            writeln!(w, "EDGE — отдельный журнал (не прибавлять к SECURITY)")?;
            common(w, &edge.summary)?;
            writeln!(
                w,
                "Заявленные поисковые/общие краулеры: {}; ИИ-агенты: {}. Проверка личности недоступна.",
                class_requests(edge, "crawler_claimed"),
                class_requests(edge, "ai_crawler_claimed")
            )?;
            writeln!(
                w,
                "EDGE: кандидаты в сканеры {}; прочие разрешённые {}; неизвестные запрещённые {}.",
                class_requests(edge, "scanner_candidate"),
                class_requests(edge, "allowed_other"),
                class_requests(edge, "unmatched")
            )?;
            let Some(e) = &edge.effectiveness else {
                return Err(io::Error::other("missing EDGE totals"));
            };
            writeln!(
                w,
                "Отсечено периметром: {} ({}); со следами upstream: {}; запретов с upstream: {}.",
                e.perimeter_denied_without_upstream,
                share(e.perimeter_denied_without_upstream, edge.summary.requests),
                e.with_upstream_evidence,
                edge.forwarded_denials
            )?;
            writeln!(
                w,
                "Сигналы upstream: {}; dry-run: {}.",
                e.upstream_signals, e.upstream_would_reject
            )?;
            writeln!(
                w,
                "Сверка: {}. Совпадение агрегатов не доказывает полноту. Исторический локальный трафик и ИИ могут оставаться нераспознанными.",
                if matched {
                    "наблюдаемые агрегаты совпадают"
                } else {
                    "РАСХОЖДЕНИЕ"
                }
            )
        },
        warn,
    )
}

pub fn edge(r: &EdgeReport, warn: bool) -> Result<bool> {
    print(
        |w| {
            common(w, &r.summary)?;
            let monitoring = r.classes.get("monitoring").map_or(0, |g| g.requests);
            writeln!(
                w,
                "Инфраструктурный мониторинг {}. Остальные запросы {}.",
                monitoring,
                r.summary.requests.saturating_sub(monitoring)
            )?;
            let Some(e) = &r.effectiveness else {
                return Err(io::Error::other("missing EDGE totals"));
            };
            writeln!(
                w,
                "Отсечено по правилам периметра {} ({})",
                e.perimeter_denied_without_upstream,
                share(e.perimeter_denied_without_upstream, r.summary.requests)
            )?;
            writeln!(
                w,
                "Есть признаки upstream {}. Остальные без upstream {}.",
                e.with_upstream_evidence, e.other_without_upstream
            )?;
            writeln!(
                w,
                "Запреты EDGE с upstream {}. Сигналы для проверки {}. Из них dry-run {}.",
                r.forwarded_denials, e.upstream_signals, e.upstream_would_reject
            )?;
            writeln!(w, "Маршруты с сигналами {:?}", e.upstream_signals_by_route)
        },
        warn,
    )
}
