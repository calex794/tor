//! Aggregate-only Fail2ban observations from the isolated root collector.
use super::{date, metrics, opt};
use serde::Deserialize;
use std::{fmt::Write, fs::File, io::Read, path::Path};
use time::OffsetDateTime;

const PATH: &str = "/var/lib/tor-security-dashboard/fail2ban/latest.json";
const LIMIT: u64 = 16 * 1024;
const STALE: u64 = 1800;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Durations {
    #[serde(rename = "1")]
    one: u64,
    #[serde(rename = "7")]
    seven: u64,
    #[serde(rename = "30")]
    thirty: u64,
    #[serde(rename = "90")]
    ninety: u64,
    #[serde(rename = "365")]
    year: u64,
    other: u64,
    permanent: u64,
}

impl Durations {
    fn rows(&self) -> [(&'static str, u64); 7] {
        [
            ("1 сутки", self.one),
            ("7 суток", self.seven),
            ("30 суток", self.thirty),
            ("90 суток", self.ninety),
            ("365 суток", self.year),
            ("Другой срок", self.other),
            ("Бессрочные", self.permanent),
        ]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    from: u64,
    to: u64,
    purge_age_seconds: Option<u64>,
    recorded_bans: u64,
    repeat_records: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    version: u8,
    observed_at: u64,
    currently_failed: u64,
    total_failed: u64,
    currently_banned: u64,
    total_banned: u64,
    active_durations: Option<Durations>,
    history: Option<History>,
}

impl Report {
    fn valid(&self, now: u64) -> bool {
        self.version == 1
            && self.observed_at <= now
            && self.active_durations.as_ref().is_none_or(|d| {
                d.rows()
                    .iter()
                    .try_fold(0u64, |sum, (_, n)| sum.checked_add(*n))
                    == Some(self.currently_banned)
            })
            && self.history.as_ref().is_none_or(|h| {
                h.to == self.observed_at
                    && h.to.checked_sub(h.from) == Some(86400)
                    && h.repeat_records <= h.recorded_bans
            })
    }
}

fn load() -> Option<Report> {
    let path = Path::new(PATH);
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

fn render(r: &Report, now: u64, full: bool) -> Option<String> {
    if !r.valid(now) {
        return None;
    }
    let mut out = String::new();
    write!(
        out,
        "<p>Состояние jail tor-wordpress на {}. Возраст данных: {} мин.</p>",
        date(r.observed_at),
        (now - r.observed_at) / 60
    )
    .ok()?;
    if now - r.observed_at > STALE {
        out.push_str("<p role=\"alert\">Снимок Fail2ban устарел. Это последнее наблюдение, а не текущее состояние.</p>");
    }
    metrics(
        &mut out,
        "Fail2ban — отдельный механизм блокировки",
        &[
            ("Активные баны", r.currently_banned.to_string()),
            ("Текущие нарушения", r.currently_failed.to_string()),
            ("Всего банов по счётчику jail", r.total_banned.to_string()),
            (
                "Всего нарушений по счётчику jail",
                r.total_failed.to_string(),
            ),
        ],
    )?;
    out.push_str("<p>Накопительные счётчики jail не являются статистикой последних суток и могут обнуляться при перезапуске. Баны IP не складываются с запросами EDGE.</p>");
    if !full {
        out.push_str("<p><a href=\"/odmen/security/traffic?view=bans\">Сроки банов и суточная история Fail2ban</a></p>");
        return Some(out);
    }
    if let Some(d) = &r.active_durations {
        let rows = d.rows().map(|(label, count)| (label, count.to_string()));
        metrics(&mut out, "Фактические сроки активных банов", &rows)?;
        out.push_str("<p>Сроки берутся из действующих tickets Fail2ban, а не из предположений о настроенной политике.</p>");
    } else {
        out.push_str("<p>Распределение сроков недоступно: список активных банов изменился либо формат не поддерживается.</p>");
    }
    if let Some(h) = &r.history {
        write!(
            out,
            "<p>Сохранённые записи базы Fail2ban: {} — {}.</p>",
            date(h.from),
            date(h.to)
        )
        .ok()?;
        metrics(
            &mut out,
            "Последние 24 часа — записи банов",
            &[
                ("Записано банов", h.recorded_bans.to_string()),
                ("Записи с повторным баном", h.repeat_records.to_string()),
                ("Срок очистки базы, секунд", opt(h.purge_age_seconds)),
            ],
        )?;
        if h.purge_age_seconds.is_none_or(|age| age < 86400) {
            out.push_str("<p role=\"alert\">Срок хранения базы неизвестен или меньше суток. История может быть неполной.</p>");
        }
        out.push_str("<p>Это записи, сохранившиеся в базе, а не полный журнал firewall. Истечение срока и фактический разбан по ним не подтверждаются.</p>");
    } else {
        out.push_str("<p>Суточная история Fail2ban недоступна.</p>");
    }
    Some(out)
}

async fn body(full: bool) -> String {
    tokio::task::spawn_blocking(move || {
        let report = load()?;
        let now = OffsetDateTime::now_utc().unix_timestamp().try_into().ok()?;
        render(&report, now, full)
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_else(|| {
        "<p>Нет доступного отчёта Fail2ban. Это не означает отсутствие блокировок.</p>".to_owned()
    })
}

pub(super) async fn summary() -> String {
    body(false).await
}

pub(super) async fn landing() -> String {
    tokio::task::spawn_blocking(|| {
        let r = load()?;
        let now = OffsetDateTime::now_utc().unix_timestamp().try_into().ok()?;
        if !r.valid(now) {
            return None;
        }
        let freshness = if now - r.observed_at > STALE {
            " — снимок устарел"
        } else {
            ""
        };
        Some(format!(
            "<p><a href=\"/odmen/security/traffic?view=bans\">Активные баны Fail2ban</a>: {} ({} UTC{freshness}).</p>",
            r.currently_banned,
            date(r.observed_at)
        ))
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_else(|| "<p>Активные баны Fail2ban: нет данных.</p>".to_owned())
}

pub(in super::super) async fn page() -> String {
    format!(
        r#"<section class="section"><div class="container admin-traffic">
        <h1>Безопасность: блокировки Fail2ban</h1>
        <p><a href="/odmen/security/traffic?view=vps">Статистика VPS</a> ·
        <a href="/odmen/security/traffic?view=history">История</a> ·
        <a href="/odmen/security/traffic?view=process">Счётчики процесса</a> ·
        <a href="/odmen/security/traffic?view=errors">Ошибки страниц</a></p>
        {}
        </div></section>"#,
        body(true).await
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_bans_are_not_daily_counters() {
        let r: Report = serde_json::from_value(serde_json::json!({
            "version": 1, "observed_at": 100000,
            "currently_failed": 0, "total_failed": 4,
            "currently_banned": 2, "total_banned": 14,
            "active_durations": {"1":1,"7":1,"30":0,"90":0,"365":0,"other":0,"permanent":0},
            "history": {"from":13600,"to":100000,"purge_age_seconds":63072000,
                        "recorded_bans":3,"repeat_records":1}
        }))
        .unwrap();
        let markup = render(&r, 101900, true).unwrap();
        assert!(markup.contains("Снимок Fail2ban устарел"));
        assert!(markup.contains("Активные баны</dt><dd>2"));
        assert!(markup.contains("Всего банов по счётчику jail</dt><dd>14"));
        assert!(markup.contains("Записано банов</dt><dd>3"));
        assert!(render(&r, 99999, true).is_none());
    }
}
