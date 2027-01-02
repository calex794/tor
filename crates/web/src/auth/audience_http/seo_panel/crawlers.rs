//! Bounded read-only crawler identity summary, not an authorization decision.
use serde::Deserialize;
use std::fmt::Write;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Counts {
    requests: u64,
    http_404: u64,
    http_5xx: u64,
}

impl Counts {
    fn valid(&self) -> bool {
        self.requests <= 150_000
            && self.http_404 <= self.requests
            && self.http_5xx <= self.requests - self.http_404
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct States {
    verified: Counts,
    mismatch: Counts,
    unknown: Counts,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    provider: String,
    states: States,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    schema: String,
    from: i64,
    to: i64,
    partial: bool,
    invalid: u64,
    lookups: u64,
    rows: Vec<Row>,
}

impl Report {
    fn valid(&self, now: i64) -> bool {
        self.schema == "tor.seo.crawlers.v1"
            && (now - 1800..=now).contains(&self.to)
            && self.from == self.to - 3600
            && self.invalid <= 150_000
            && self.lookups <= 32
            && self.rows.len() == 3
            && ["google", "yandex", "bing"]
                .iter()
                .all(|provider| self.rows.iter().filter(|r| r.provider == *provider).count() == 1)
            && self.rows.iter().all(|r| {
                [&r.states.verified, &r.states.mismatch, &r.states.unknown]
                    .iter()
                    .all(|c| c.valid())
            })
            && self
                .rows
                .iter()
                .map(|r| {
                    r.states.verified.requests
                        + r.states.mismatch.requests
                        + r.states.unknown.requests
                })
                .sum::<u64>()
                + self.invalid
                <= 150_000
    }

    fn render(&self, out: &mut String) {
        let Ok(start) = time::OffsetDateTime::from_unix_timestamp(self.from) else {
            return;
        };
        let Ok(end) = time::OffsetDateTime::from_unix_timestamp(self.to) else {
            return;
        };
        write!(out, "<p>Наблюдаемые запросы к публичным формам URL за час: {} {} — {} {} UTC. Проверок DNS: {}.</p>", start.date(), start.time(), end.date(), end.time(), self.lookups).unwrap();
        if self.partial {
            write!(
                out,
                "<p role=alert>Неполное наблюдение. Некорректных записей: {}.</p>",
                self.invalid
            )
            .unwrap();
        }
        out.push_str("<table><thead><tr><th>Поисковик</th><th>Подтверждён источник</th><th>DNS не совпадает</th><th>Не проверено</th><th>404 / 5xx подтверждённых</th></tr></thead><tbody>");
        for (provider, title) in [("google", "Google"), ("yandex", "Яндекс"), ("bing", "Bing")]
        {
            if let Some(row) = self.rows.iter().find(|r| r.provider == provider) {
                let s = &row.states;
                write!(
                    out,
                    "<tr><td>{title}</td><td>{}</td><td>{}</td><td>{}</td><td>{} / {}</td></tr>",
                    s.verified.requests,
                    s.mismatch.requests,
                    s.unknown.requests,
                    s.verified.http_404,
                    s.verified.http_5xx
                )
                .unwrap();
            }
        }
        out.push_str("</tbody></table><p>Это оценка источника по прямой и обратной DNS-проверке с кешем, не число уникальных роботов или проиндексированных страниц. DNS-сбой не считается подделкой. Наблюдение не меняет права доступа и антибот-лимиты.</p>");
    }
}

pub(super) async fn render(out: &mut String) {
    let report = tokio::task::spawn_blocking(|| {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        super::reports::load::<Report>("crawlers/summary.json").filter(|r| r.valid(now))
    })
    .await
    .ok()
    .flatten();
    out.push_str("<h2>Подтверждение поисковых роботов</h2>");
    if let Some(report) = report {
        report.render(out);
    } else {
        out.push_str(
            "<p>Нет свежего отчёта DNS-проверок. Подтверждённые посещения неизвестны.</p>",
        );
    }
}
