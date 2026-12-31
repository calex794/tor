//! Durable closed calendar-month rollups. Never sum distinct IPs or P95.
use super::{Day, History, DAILY, DAY};
use crate::dashboard::{invalid, publish, read};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::Path};
use time::{Date, Month, OffsetDateTime};

const MAX_MONTHS: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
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

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u8,
    months: BTreeMap<u64, Rollup>,
}

fn rollups(history: &History, latest: u64) -> Option<BTreeMap<u64, Rollup>> {
    let mut result = BTreeMap::new();
    for (&stamp, day) in &history.days {
        let (start, end) = bounds(stamp)?;
        if end > latest {
            continue;
        }
        let rollup = result.entry(start).or_insert_with(|| Rollup {
            end,
            ..Rollup::default()
        });
        rollup.add(day)?;
    }
    Some(result)
}

fn merge(archive: &mut Archive, recent: BTreeMap<u64, Rollup>, latest: u64) -> Option<bool> {
    if archive.version != 1
        || archive.months.len() > MAX_MONTHS
        || archive
            .months
            .iter()
            .any(|(&start, month)| !month.valid(start, latest))
    {
        return None;
    }
    let floor = latest.saturating_sub(DAILY.retention * DAY);
    let mut changed = false;
    for (start, month) in recent {
        if !month.valid(start, latest) {
            return None;
        }
        if let Some(old) = archive.months.get(&start) {
            // A month straddling the retention boundary may have lost days.
            // Never replace a previously archived month with a smaller subset.
            if start < floor || month.saved < old.saved || old == &month {
                continue;
            }
        }
        archive.months.insert(start, month);
        changed = true;
    }
    (archive.months.len() <= MAX_MONTHS).then_some(changed)
}

pub(super) fn archive(dir: &Path, latest: u64) -> io::Result<()> {
    let daily: History =
        serde_json::from_value(read(&dir.join("history.json"))?).map_err(|_| invalid())?;
    if !daily.valid(latest, DAILY) {
        return Err(invalid());
    }
    let path = dir.join("history-months.json");
    let mut archive: Archive = if path.try_exists()? {
        serde_json::from_value(read(&path)?).map_err(|_| invalid())?
    } else {
        Archive {
            version: 1,
            months: BTreeMap::new(),
        }
    };
    let recent = rollups(&daily, latest).ok_or_else(invalid)?;
    if merge(&mut archive, recent, latest).ok_or_else(invalid)? {
        let value = serde_json::to_value(archive).map_err(|_| invalid())?;
        publish(dir, "history-months", &value)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(year: i32, month: Month, day: u8) -> u64 {
        Date::from_calendar_date(year, month, day)
            .unwrap()
            .midnight()
            .assume_utc()
            .unix_timestamp()
            .try_into()
            .unwrap()
    }

    #[test]
    fn month_bounds_include_leap_days_and_year_boundary() {
        let feb = stamp(2028, Month::February, 1);
        assert_eq!(bounds(feb), Some((feb, feb + 29 * DAY)));
        let dec = stamp(2027, Month::December, 31);
        assert_eq!(
            bounds(dec),
            Some((
                stamp(2027, Month::December, 1),
                stamp(2028, Month::January, 1)
            ))
        );
    }

    #[test]
    fn retention_never_replaces_archived_month_with_partial_subset() {
        let start = stamp(2024, Month::January, 1);
        let end = stamp(2024, Month::February, 1);
        let latest = stamp(2027, Month::January, 1);
        let mut archive = Archive {
            version: 1,
            months: BTreeMap::from([(
                start,
                Rollup {
                    end,
                    saved: 31,
                    requests: 310,
                    external: 31,
                    ..Rollup::default()
                },
            )]),
        };
        let subset = Rollup {
            end,
            saved: 3,
            requests: 30,
            external: 3,
            ..Rollup::default()
        };
        assert_eq!(
            merge(&mut archive, BTreeMap::from([(start, subset)]), latest),
            Some(false)
        );
        assert_eq!(archive.months[&start].saved, 31);
    }
}
