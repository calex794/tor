//! Read-only durable month archive, merged with recent UTC days for display.
use super::{date, Day, History, DAY, LIMIT, ROOT};
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write, fs::File, io::Read, path::Path};
use time::{Date, Month, OffsetDateTime};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rollup {
    end: u64,
    saved: u64,
    partial: u64,
    requests: u64,
    external: u64,
    edge_requests: u64,
    blocked: u64,
    errors: u64,
    peak: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u8,
    months: BTreeMap<u64, Rollup>,
}

fn bounds(timestamp: u64) -> Option<(u64, u64)> {
    let date = OffsetDateTime::from_unix_timestamp(timestamp.try_into().ok()?)
        .ok()?
        .date();
    let month = date.month();
    let start = Date::from_calendar_date(date.year(), month, 1).ok()?;
    let (year, next) = if month == Month::December {
        (date.year().checked_add(1)?, Month::January)
    } else {
        (date.year(), month.next())
    };
    let end = Date::from_calendar_date(year, next, 1).ok()?;
    Some((
        start
            .midnight()
            .assume_utc()
            .unix_timestamp()
            .try_into()
            .ok()?,
        end.midnight()
            .assume_utc()
            .unix_timestamp()
            .try_into()
            .ok()?,
    ))
}

impl Rollup {
    fn add(&mut self, day: &Day) -> Option<()> {
        self.saved = self.saved.checked_add(1)?;
        self.partial = self.partial.checked_add(u64::from(day.partial))?;
        self.requests = self.requests.checked_add(day.requests)?;
        self.external = self.external.checked_add(day.external)?;
        self.edge_requests = self.edge_requests.checked_add(day.edge_requests)?;
        self.blocked = self.blocked.checked_add(day.blocked)?;
        self.errors = self.errors.checked_add(day.http_5xx)?;
        self.peak = self.peak.max(day.peak_rpm);
        Some(())
    }

    fn valid(&self, start: u64, latest: u64) -> bool {
        bounds(start) == Some((start, self.end))
            && self.end <= latest
            && self.saved > 0
            && self.saved <= (self.end - start) / DAY
            && self.partial <= self.saved
            && self.external <= self.requests
            && self.blocked <= self.edge_requests
            && self.errors <= self.requests
            && self.peak <= self.requests
    }
}

fn load(path: &Path, latest: u64) -> Option<BTreeMap<u64, Rollup>> {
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
    let archive: Archive = serde_json::from_slice(&bytes).ok()?;
    if archive.version != 1
        || archive.months.len() > 4096
        || archive
            .months
            .iter()
            .any(|(&start, month)| !month.valid(start, latest))
    {
        return None;
    }
    Some(archive.months)
}

pub(super) fn render(history: &History, latest: u64) -> Option<String> {
    let durable = load(&Path::new(ROOT).join("history-months.json"), latest);
    render_with_archive(history, latest, durable)
}

fn render_with_archive(
    history: &History,
    latest: u64,
    durable: Option<BTreeMap<u64, Rollup>>,
) -> Option<String> {
    let missing_archive = durable.is_none();
    let mut months = durable.unwrap_or_default();
    let mut recent = BTreeMap::<u64, Rollup>::new();
    let earliest = latest.saturating_sub(730 * DAY);
    for (&start, day) in history.days.range(earliest..latest) {
        let (key, end) = bounds(start)?;
        recent
            .entry(key)
            .or_insert_with(|| Rollup {
                end,
                ..Rollup::default()
            })
            .add(day)?;
    }
    for (key, month) in recent {
        // Do not add a closed month twice or replace its durable full total
        // with a subset still present in the rolling daily history.
        if months
            .get(&key)
            .is_none_or(|old| month.saved >= old.saved && key >= earliest)
        {
            months.insert(key, month);
        }
    }
    let mut out = String::new();
    if missing_archive {
        out.push_str("<p role=\"alert\">Долговременный месячный архив недоступен. Показаны только сохранённые суточные записи.</p>");
    }
    out.push_str("<p>Итоги по сохранённым завершённым суткам UTC. Пропущенные дни и месяцы не считаются нулевой активностью. Уникальные источники и P95 не складываются.</p><div class=\"admin-traffic__history\"><table><caption>Месяцы UTC</caption><thead><tr><th>Месяц</th><th>Сохранено суток / всего</th><th>Неполных</th><th>Все запросы</th><th>Внешние</th><th>Отсечено EDGE</th><th>5xx</th><th>Пиковый RPM</th></tr></thead><tbody>");
    for (&key, m) in months.iter().rev() {
        let stamp = date(key);
        let label = stamp.get(..7)?;
        let expected = (m.end - key) / DAY;
        write!(
            out,
            "<tr><th scope=\"row\">{label}</th><td>{}/{expected}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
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
