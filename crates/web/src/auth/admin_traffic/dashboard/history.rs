//! Server-rendered history of completed UTC calendar days.
use super::{date, opt, ROOT};
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write, fs::File, io::Read, path::Path};
use time::OffsetDateTime;

const DAY: u64 = 86400;
const RETENTION: u64 = 730;
const LIMIT: u64 = 256 * 1024;
const RANGES: [u64; 5] = [7, 30, 90, 365, 730];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Day {
    requests: u64,
    external: u64,
    monitoring: u64,
    local: u64,
    edge_requests: u64,
    blocked: u64,
    forwarded_denials: u64,
    signals: u64,
    http_5xx: u64,
    peak_rpm: u64,
    sources: Option<u64>,
    p95_ms: Option<u64>,
    matched: bool,
    partial: bool,
}

impl Day {
    fn valid(&self) -> bool {
        self.external
            .checked_add(self.monitoring)
            .and_then(|n| n.checked_add(self.local))
            == Some(self.requests)
            && self.blocked <= self.edge_requests
            && self.forwarded_denials <= self.edge_requests
            && self.signals <= self.edge_requests
            && self.http_5xx <= self.requests
            && self.peak_rpm <= self.requests
            && self.sources.is_none_or(|n| n <= self.external)
            && (!self.matched || self.requests == self.edge_requests)
            && (self.matched || self.partial)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    version: u8,
    days: BTreeMap<u64, Day>,
}

fn load(path: &Path) -> Option<History> {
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

fn render(history: History, days: u64, now: u64) -> Option<String> {
    let end = now.checked_sub(900)? / DAY * DAY;
    if history.version != 1
        || history.days.len() > RETENTION as usize
        || history.days.iter().any(|(start, day)| {
            start % DAY != 0 || start.checked_add(DAY).is_none_or(|last| last > end) || !day.valid()
        })
        || !RANGES.contains(&days)
    {
        return None;
    }
    let first = end.checked_sub(days * DAY)?;
    let mut out = String::new();
    let mut available = 0u64;
    let mut partial = 0u64;
    let max = history
        .days
        .range(first..end)
        .map(|(_, day)| day.external)
        .max()
        .unwrap_or(0);
    out.push_str("<div class=\"admin-traffic__history\"><table><caption>Завершённые сутки UTC, без пересечения окон</caption><thead><tr><th scope=\"col\">Дата UTC</th><th scope=\"col\">Все запросы</th><th scope=\"col\">Внешний трафик</th><th scope=\"col\">Мониторинг</th><th scope=\"col\">Отсечено EDGE</th><th scope=\"col\">Уникальные источники</th><th scope=\"col\">P95, мс</th><th scope=\"col\">5xx</th><th scope=\"col\">Состояние</th></tr></thead><tbody>");
    for offset in (0..days).rev() {
        let start = first + offset * DAY;
        let stamp = date(start);
        let label = stamp.get(..10).unwrap_or("—");
        let Some(day) = history.days.get(&start) else {
            write!(
                out,
                "<tr><th scope=\"row\">{label}</th><td colspan=\"8\">Нет сохранённых данных</td></tr>"
            )
            .ok()?;
            continue;
        };
        available += 1;
        partial += u64::from(day.partial);
        let state = if !day.matched {
            "Расхождение журналов"
        } else if day.partial {
            "Неполное наблюдение"
        } else {
            "Наблюдаемые агрегаты совпадают"
        };
        let meter = if max > 0 {
            format!(
                "<meter min=\"0\" max=\"{max}\" value=\"{}\" aria-label=\"Внешние запросы\"></meter>",
                day.external
            )
        } else {
            String::new()
        };
        write!(
            out,
            "<tr><th scope=\"row\">{label}</th><td>{}</td><td>{} {meter}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{state}</td></tr>",
            day.requests,
            day.external,
            day.monitoring,
            day.blocked,
            opt(day.sources),
            opt(day.p95_ms),
            day.http_5xx,
        )
        .ok()?;
    }
    out.push_str("</tbody></table></div>");
    let coverage = format!(
        "<p>Сохранено суток: {available} из {days}. Неполных: {partial}. Пропуски не считаются нулевой активностью. Уникальные источники и P95 не складываются между днями.</p>"
    );
    out.insert_str(0, &coverage);
    Some(out)
}

pub(in super::super) fn selected(query: &str) -> u64 {
    query
        .split('&')
        .find_map(|part| part.strip_prefix("days="))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| RANGES.contains(value))
        .unwrap_or(30)
}

pub(in super::super) async fn page(days: u64) -> String {
    let mut out = String::from("<section class=\"section\"><div class=\"container admin-traffic\"><h1>Безопасность: история VPS</h1><p><a href=\"/odmen/security/traffic?view=vps\">Текущая статистика VPS</a> · <a href=\"/odmen/security/traffic?view=process\">Счётчики процесса</a> · <a href=\"/odmen/security/traffic?view=bans\">Блокировки</a> · <a href=\"/odmen/security/traffic?view=errors\">Ошибки страниц</a></p><nav aria-label=\"Период истории\">");
    for range in RANGES {
        let current = if range == days {
            " aria-current=\"page\""
        } else {
            ""
        };
        let _ = write!(
            out,
            "<a href=\"/odmen/security/traffic?view=history&amp;days={range}\"{current}>{range} сут.</a> "
        );
    }
    out.push_str("</nav>");
    let body = tokio::task::spawn_blocking(move || {
        let history = load(&Path::new(ROOT).join("history.json"))?;
        let now = OffsetDateTime::now_utc().unix_timestamp().try_into().ok()?;
        render(history, days, now)
    })
    .await
    .ok()
    .flatten();
    out.push_str(body.as_deref().unwrap_or(
        "<p>Исторические данные недоступны. Отсутствие архива не означает отсутствие трафика.</p>",
    ));
    out.push_str("</div></section>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_days_are_not_zeroes() {
        let history = History {
            version: 1,
            days: BTreeMap::new(),
        };
        let markup = render(history, 7, 20 * DAY + 900).unwrap();
        assert_eq!(markup.matches("Нет сохранённых данных").count(), 7);
        assert!(markup.contains("Сохранено суток: 0 из 7"));
        assert_eq!(selected("days=999999"), 30);
    }
}
