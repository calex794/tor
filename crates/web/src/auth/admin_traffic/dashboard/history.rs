//! Server-rendered history of completed UTC buckets.
use super::{date, opt, ROOT};
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write, fs::File, io::Read, path::Path};
use time::OffsetDateTime;

const DAY: u64 = 86400;
const LIMIT: u64 = 2 * 1024 * 1024;
const RANGES: [u64; 5] = [7, 30, 90, 365, 730];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grain {
    Day,
    Hour,
    Quarter,
    Month,
}

impl Grain {
    fn key(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Hour => "hour",
            Self::Quarter => "quarter",
            Self::Month => "month",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Day => "Сутки",
            Self::Hour => "Часы",
            Self::Quarter => "15 минут",
            Self::Month => "Месяцы",
        }
    }

    fn seconds(self) -> u64 {
        match self {
            Self::Day | Self::Month => DAY,
            Self::Hour => 3600,
            Self::Quarter => 900,
        }
    }

    fn retention(self) -> u64 {
        match self {
            Self::Day | Self::Month => 730,
            Self::Hour => 90,
            Self::Quarter => 30,
        }
    }

    fn file(self) -> &'static str {
        match self {
            Self::Day | Self::Month => "history.json",
            Self::Hour => "history-hours.json",
            Self::Quarter => "history-quarters.json",
        }
    }
}

#[derive(Clone, Copy)]
pub(in super::super) struct Filter {
    grain: Grain,
    days: u64,
    offset: u64,
}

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

fn render(history: History, filter: Filter, now: u64) -> Option<String> {
    let seconds = filter.grain.seconds();
    let latest = now.checked_sub(900)? / seconds * seconds;
    if history.version != 1
        || history.days.len() as u64 > filter.grain.retention() * DAY / seconds
        || history.days.iter().any(|(start, day)| {
            start % seconds != 0
                || start.checked_add(seconds).is_none_or(|last| last > latest)
                || !day.valid()
        })
    {
        return None;
    }
    if filter.grain == Grain::Month {
        return render_months(&history, latest);
    }
    let end = latest.checked_sub(filter.offset * DAY)?;
    let first = end.checked_sub(filter.days * DAY)?;
    let count = filter.days * DAY / seconds;
    let mut out = String::new();
    let mut available = 0u64;
    let mut partial = 0u64;
    let max = history
        .days
        .range(first..end)
        .map(|(_, day)| day.external)
        .max()
        .unwrap_or(0);
    out.push_str("<div class=\"admin-traffic__history\"><table><caption>Завершённые интервалы UTC, без пересечения окон</caption><thead><tr><th scope=\"col\">Дата UTC</th><th scope=\"col\">Все запросы</th><th scope=\"col\">Внешний трафик</th><th scope=\"col\">Мониторинг</th><th scope=\"col\">Отсечено EDGE</th><th scope=\"col\">Уникальные источники</th><th scope=\"col\">P95, мс</th><th scope=\"col\">5xx</th><th scope=\"col\">Состояние</th></tr></thead><tbody>");
    for offset in (0..count).rev() {
        let start = first + offset * seconds;
        let stamp = date(start);
        let label = if filter.grain == Grain::Day {
            stamp.get(..10).unwrap_or("—")
        } else {
            stamp.get(..16).unwrap_or("—")
        };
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
        "<p>Сохранено интервалов: {available} из {count}. Неполных: {partial}. Пропуски не считаются нулевой активностью. Уникальные источники и P95 не складываются между интервалами.</p>"
    );
    out.insert_str(0, &coverage);
    Some(out)
}

// Monthly view is a sum of the retained non-overlapping UTC days only.
// It intentionally omits unique-source and latency percentiles.
#[derive(Default)]
struct Month {
    saved: u64,
    partial: u64,
    external: u64,
    blocked: u64,
    requests: u64,
    errors: u64,
    peak: u64,
}

fn render_months(history: &History, latest: u64) -> Option<String> {
    let mut months: BTreeMap<String, Month> = BTreeMap::new();
    let earliest = latest.saturating_sub(730 * DAY);
    for (start, day) in history.days.range(earliest..latest) {
        let stamp = date(*start);
        let key = stamp.get(..7)?;
        if key.len() != 7 || !key.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            return None;
        }
        let m = months.entry(key.to_owned()).or_default();
        m.saved += 1;
        m.partial += u64::from(day.partial);
        m.external = m.external.checked_add(day.external)?;
        m.blocked = m.blocked.checked_add(day.blocked)?;
        m.requests = m.requests.checked_add(day.requests)?;
        m.errors = m.errors.checked_add(day.http_5xx)?;
        m.peak = m.peak.max(day.peak_rpm);
    }
    let mut out = String::from("<p>Итоги только по сохранённым завершённым суткам. Пропущенные дни и месяцы не считаются нулевой активностью. Старые месяцы ограничены глубиной суточного архива (730 суток); текущий месяц неполный.</p><div class=\"admin-traffic__history\"><table><caption>Месяцы UTC</caption><thead><tr><th>Месяц</th><th>Сохранено суток</th><th>Неполных</th><th>Все запросы</th><th>Внешние</th><th>Отсечено EDGE</th><th>5xx</th><th>Пиковый RPM</th></tr></thead><tbody>");
    for (key, m) in months.iter().rev() {
        write!(
            out,
            "<tr><th scope=\"row\">{key}</th><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            m.saved, m.partial, m.requests, m.external, m.blocked, m.errors, m.peak
        )
        .ok()?;
    }
    if months.is_empty() {
        out.push_str("<tr><td colspan=\"8\">Нет сохранённых данных</td></tr>");
    }
    out.push_str("</tbody></table></div>");
    Some(out)
}

pub(in super::super) fn selected(query: &str) -> Filter {
    let param = |name: &str| {
        query
            .split('&')
            .filter_map(|part| part.split_once('='))
            .find_map(|(key, value)| (key == name).then_some(value))
    };
    let grain = match param("grain") {
        Some("hour") => Grain::Hour,
        Some("quarter") => Grain::Quarter,
        Some("month") => Grain::Month,
        _ => Grain::Day,
    };
    let days = if grain == Grain::Day {
        param("days")
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| RANGES.contains(value))
            .unwrap_or(30)
    } else {
        1
    };
    let offset = if matches!(grain, Grain::Hour | Grain::Quarter) {
        param("offset")
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| *value < grain.retention())
            .unwrap_or(0)
    } else {
        0
    };
    Filter {
        grain,
        days,
        offset,
    }
}

pub(in super::super) async fn page(filter: Filter) -> String {
    let mut out = String::from("<section class=\"section\"><div class=\"container admin-traffic\"><h1>Безопасность: история VPS</h1><p><a href=\"/odmen/security/traffic?view=vps\">Текущая статистика VPS</a> · <a href=\"/odmen/security/traffic?view=process\">Счётчики процесса</a> · <a href=\"/odmen/security/traffic?view=bans\">Блокировки</a> · <a href=\"/odmen/security/traffic?view=errors\">Ошибки страниц</a></p><nav aria-label=\"Детализация\">");
    for grain in [Grain::Quarter, Grain::Hour, Grain::Day, Grain::Month] {
        let current = if grain == filter.grain {
            " aria-current=\"page\""
        } else {
            ""
        };
        let _ = write!(
            out,
            "<a href=\"/odmen/security/traffic?view=history&amp;grain={}\"{current}>{}</a> ",
            grain.key(),
            grain.label()
        );
    }
    out.push_str("</nav>");
    if filter.grain == Grain::Day {
        out.push_str("<nav aria-label=\"Период истории\">");
        for range in RANGES {
            let current = if range == filter.days {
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
    } else if matches!(filter.grain, Grain::Hour | Grain::Quarter) {
        let grain = filter.grain.key();
        let _ = write!(
            out,
            "<nav aria-label=\"Сдвиг окна\">Сдвиг: {} сут. ",
            filter.offset
        );
        if filter.offset > 0 {
            let _ = write!(
                out,
                "<a href=\"/odmen/security/traffic?view=history&amp;grain={grain}&amp;offset={}\">Новее</a> ",
                filter.offset - 1
            );
        }
        if filter.offset + 1 < filter.grain.retention() {
            let _ = write!(
                out,
                "<a href=\"/odmen/security/traffic?view=history&amp;grain={grain}&amp;offset={}\">Раньше</a> ",
                filter.offset + 1
            );
        }
        out.push_str("</nav>");
    }
    let body = tokio::task::spawn_blocking(move || {
        let history = load(&Path::new(ROOT).join(filter.grain.file()))?;
        let now = OffsetDateTime::now_utc().unix_timestamp().try_into().ok()?;
        render(history, filter, now)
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
    fn short_history_ranges_are_bounded() {
        let h = || History {
            version: 1,
            days: BTreeMap::new(),
        };
        let hour = selected("grain=hour&offset=89");
        assert_eq!(hour.offset, 89);
        assert_eq!(selected("grain=hour&offset=90").offset, 0);
        let now = 100 * DAY + 900;
        assert_eq!(
            render(h(), hour, now)
                .unwrap()
                .matches("Нет сохранённых данных")
                .count(),
            24
        );
        let q = selected("grain=quarter&offset=29");
        assert_eq!(q.offset, 29);
        assert_eq!(
            render(h(), q, now)
                .unwrap()
                .matches("Нет сохранённых данных")
                .count(),
            96
        );
        assert!(render(h(), selected("grain=month"), now)
            .unwrap()
            .contains("Нет сохранённых данных"));
    }

    #[test]
    fn missing_days_are_not_zeroes() {
        let history = History {
            version: 1,
            days: BTreeMap::new(),
        };
        let markup = render(history, selected("days=7"), 20 * DAY + 900).unwrap();
        assert_eq!(markup.matches("Нет сохранённых данных").count(), 7);
        assert!(markup.contains("Сохранено интервалов: 0 из 7"));
        assert_eq!(selected("days=999999").days, 30);
    }
}
