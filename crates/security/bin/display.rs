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
pub fn report(r: &IntelligenceReport, warn: bool) -> Result<bool> {
    print(
        |w| {
            common(w, &r.summary)?;
            let d = &r.breakdown;
            writeln!(
                w,
                "Инфраструктурный мониторинг {}. Остальные запросы {}.",
                r.monitoring_requests, r.non_monitoring_requests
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
                "Источников с профилем {}. Запросов за пределами лимита {}.",
                r.tracked_sources, r.untracked_source_requests
            )?;
            let mut countries: Vec<_> = d.by_country.iter().map(|(k, g)| (k, g.requests)).collect();
            countries.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
            for (country, requests) in countries.into_iter().take(10) {
                writeln!(
                    w,
                    "{country}  {requests}  {}",
                    share(requests, r.non_monitoring_requests)
                )?;
            }
            for key in &d.top_asns {
                let item = &d.by_asn[key].totals;
                writeln!(
                    w,
                    "{}  {}  из них от источников с признаками сканирования {}",
                    key, item.requests, item.scanner_source_requests
                )?;
            }
            for (network, g) in &d.by_network {
                writeln!(
                    w,
                    "Сеть (оценка) {network:?}  {}  {}",
                    g.requests,
                    share(g.requests, r.non_monitoring_requests)
                )?;
            }
            for (activity, g) in &d.by_activity {
                writeln!(
                    w,
                    "Поведение {activity:?}  {}  {}",
                    g.requests,
                    share(g.requests, r.non_monitoring_requests)
                )?;
            }
            writeln!(
                w,
                "Доля запросов от возможных сканеров {}",
                d.scanner_source_request_percent
                    .map_or_else(|| "—".into(), |x| format!("{x:.2}%"))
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
