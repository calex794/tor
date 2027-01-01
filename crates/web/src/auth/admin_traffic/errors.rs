//! Sanitized export only. Invoked after the existing live administrator gate.
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fmt::Write,
    fs::File,
    io::Read,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const EXPORT: &str = "/var/lib/tor-errors/public";
const LIMIT: u64 = 2 * 1024 * 1024;
const DAY: u64 = 86400;
const BASE: &str = "/odmen/security/traffic";
const SURFACE: &[&str] = &["all", "page", "asset", "other", "api"];
const SOURCE: &[&str] = &["all", "internal", "external", "none", "invalid"];
const STATUS: &[&str] = &[
    "all",
    "observed",
    "remains",
    "available",
    "redirect",
    "inconclusive",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    version: u8,
    start: u64,
    updated: u64,
    partial: bool,
    days: BTreeMap<u64, Day>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Day {
    eligible: u64,
    omitted: u64,
    scanner: u64,
    invalid: u64,
    overflow: u64,
    rows: BTreeMap<String, Row>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    first: u64,
    last: u64,
    hits: u64,
    sources: [u64; 4],
    refs: BTreeMap<String, u64>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Probes {
    version: u8,
    updated: u64,
    checked: u64,
    sampled: u64,
    findings: u64,
    #[serde(default)]
    defects: BTreeMap<String, u64>,
    rows: BTreeMap<String, (u64, String)>,
}

pub(super) struct Filter {
    days: u64,
    surface: usize,
    source: usize,
    status: usize,
    recent: bool,
    page: usize,
}

pub(super) fn filter(query: &str) -> Option<Filter> {
    let get = |key| {
        query
            .split('&')
            .filter_map(|s| s.split_once('='))
            .find(|p| p.0 == key)
            .map(|p| p.1)
    };
    let select = |key, items: &[&str]| items.iter().position(|v| Some(*v) == get(key)).unwrap_or(0);
    (get("view") == Some("errors")).then(|| Filter {
        days: match get("days") {
            Some("1") => 1,
            Some("30") => 30,
            _ => 7,
        },
        surface: select("surface", SURFACE),
        source: select("source", SOURCE),
        status: select("status", STATUS),
        recent: get("sort") == Some("recent"),
        page: get("page")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, 100),
    })
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    if path.canonicalize().ok()? != path || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    if file.metadata().ok()?.len() > LIMIT {
        return None;
    }
    let mut bytes = vec![];
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= LIMIT as usize).then(|| serde_json::from_slice(&bytes).ok())?
}

pub(in crate::auth) async fn seo() -> (Option<u64>, String) {
    tokio::task::spawn_blocking(|| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let today = now / DAY;
        let mut html = String::new();
        let mut latest = None;
        if let Some(r) = read::<Report>(&Path::new(EXPORT).join("summary.json")) {
            if r.version != 1 || r.partial || r.updated > now || now - r.updated >= 1800 {
                html.push_str("<p>Отчёт 404 устарел или неполон.</p>");
            } else {
                let hits = |day| {
                    let d = r.days.get(&day)?;
                    (r.start <= day * DAY && d.invalid == 0).then_some(d.eligible)
                };
                latest = hits(today - 1);
                if let (Some(a), Some(b)) = (latest, hits(today - 2)) {
                    write!(html, "<p>HTTP 404 без сканеров и исключённых адресов за два завершённых дня UTC: {b} → {a}.</p>").ok()?;
                    if a > b {
                        html.push_str("<p role=alert>Рост 404. Проверьте внутренние ссылки и страницы перехода.</p>");
                    }
                }
            }
        }
        let path = Path::new("/var/lib/tor-errors/checks/probes.json");
        if let Some(p) = read::<Probes>(path)
            && p.version == 1
            && p.updated <= now
            && now - p.updated < 7200
            && p.findings <= p.sampled
            && p.sampled <= 40
        {
            write!(html, "<p>Проверено URL из sitemap: {}. Расхождения после повторной сверки: {}.</p>", p.sampled, p.findings).ok()?;
            for key in ["404", "soft404", "redirect", "canonical", "noindex"] {
                if let Some(n) = p.defects.get(key) {
                    write!(html, "<p role=alert>{key} · {n}</p>").ok()?;
                }
            }
        } else {
            html.push_str("<p>Нет свежей выборочной проверки sitemap.</p>");
        }
        Some((latest, html))
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default()
}

fn public(path: &str) -> bool {
    matches!(
        path,
        "/" | "/catalog"
            | "/robots.txt"
            | "/sitemap.xml"
            | "/favicon.ico"
            | "/assets/site.css"
            | "/assets/site-ui.css"
    ) || path
        .strip_prefix("/books/")
        .or_else(|| path.strip_prefix("/reader/"))
        .is_some_and(|s| {
            (1..=9).contains(&s.len())
                && !s.starts_with('0')
                && s.bytes().all(|b| b.is_ascii_digit())
        })
}

fn date(ts: u64) -> String {
    i64::try_from(ts)
        .ok()
        .and_then(|t| time::OffsetDateTime::from_unix_timestamp(t).ok())
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| "—".into())
}

fn render(r: Report, probes: Option<Probes>, f: Filter, now: u64) -> Option<String> {
    if r.version != 1 || r.days.len() > 30 || r.updated > now + 60 || r.start > r.updated {
        return None;
    }
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    let (mut eligible, mut omitted, mut scanner, mut invalid, mut overflow) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    for (day, d) in r.days {
        if day > now / DAY || day + f.days <= now / DAY {
            continue;
        }
        eligible = eligible.checked_add(d.eligible)?;
        omitted = omitted.checked_add(d.omitted)?;
        scanner = scanner.checked_add(d.scanner)?;
        invalid = invalid.checked_add(d.invalid)?;
        overflow = overflow.checked_add(d.overflow)?;
        let mut count = d.overflow;
        for (key, value) in d.rows {
            let item = rows.entry(key).or_default();
            if value.first > value.last
                || value.last / DAY != day
                || value.first / DAY != day
                || value.refs.len() > 5
            {
                return None;
            }
            count = count.checked_add(value.hits)?;
            item.first = if item.first == 0 {
                value.first
            } else {
                item.first.min(value.first)
            };
            item.last = item.last.max(value.last);
            item.hits = item.hits.checked_add(value.hits)?;
            for (to, from) in item.sources.iter_mut().zip(value.sources) {
                *to = to.checked_add(from)?;
            }
            for (from, hits) in value.refs {
                if public(&from) {
                    let v = item.refs.entry(from).or_default();
                    *v = v.checked_add(hits)?;
                }
            }
        }
        if count != d.eligible || rows.len() > 5000 {
            return None;
        }
    }
    let total = eligible.checked_add(omitted)?.checked_add(scanner)?;
    let mut out = format!(
        "<p>Обновлено {}. Начало сбора {}. Период в календарных днях UTC.</p>",
        date(r.updated),
        date(r.start)
    );
    if now.saturating_sub(r.updated) >= 1800 {
        out.push_str("<p>Данные устарели.</p>");
    }
    if r.partial || invalid > 0 || overflow > 0 {
        out.push_str("<p>Неполное покрытие.</p>");
    }
    if total == 0 {
        out.push_str("<p>Нет наблюдений за период.</p>");
    }
    write!(out, "<p>HTTP 404 всего {total} · для анализа {eligible} · исключено {omitted} · сканеры {scanner} · некорректных записей {invalid} · сверх лимита {overflow}</p>").ok()?;
    let probes = probes.filter(|p| p.version == 1 && p.updated <= now && p.rows.len() <= 5000);
    if let Some(p) = &probes {
        write!(out, "<p>Выборочная проверка {} · страниц с 404 проверено {} · URL из sitemap {} · расхождений для повторной проверки {}.</p>", date(p.updated),p.checked,p.sampled,p.findings).ok()?;
    } else {
        out.push_str("<p>Повторные проверки недоступны.</p>");
    }
    out.push_str("<form method=\"get\"><input type=\"hidden\" name=\"view\" value=\"errors\">");
    for (name, label, values, names, selected) in [
        (
            "days",
            "Период",
            &["1", "7", "30"][..],
            &["Сегодня", "7 дней", "30 дней"][..],
            match f.days {
                1 => 0,
                30 => 2,
                _ => 1,
            },
        ),
        (
            "surface",
            "Тип",
            SURFACE,
            &["Все", "Страница", "Ресурс", "Другой", "API"],
            f.surface,
        ),
        (
            "source",
            "Источник",
            SOURCE,
            &["Все", "Внутренний", "Внешний", "Нет", "Некорректный"],
            f.source,
        ),
        (
            "status",
            "Статус",
            STATUS,
            &[
                "Все",
                "Наблюдение",
                "Снова 404",
                "Доступна",
                "Перенаправление",
                "Нет вывода",
            ],
            f.status,
        ),
        (
            "sort",
            "Порядок",
            &["hits", "recent"],
            &["Внутренние и частые", "Недавние"],
            usize::from(f.recent),
        ),
    ] {
        write!(out, "<label>{label} <select name=\"{name}\">").ok()?;
        for (i, (value, title)) in values.iter().zip(names).enumerate() {
            write!(
                out,
                "<option value=\"{value}\"{}>{title}</option>",
                if i == selected { " selected" } else { "" }
            )
            .ok()?;
        }
        out.push_str("</select></label> ");
    }
    out.push_str("<button>Применить</button></form><p>Источник из заголовка запроса требует проверки. Доступность страницы не подтверждает исправление ссылки.</p>");
    let mut list = Vec::new();
    for (key, row) in &rows {
        let (path, rest) = key.split_once('|')?;
        let (surface, origin) = rest.split_once('|')?;
        if !public(path)
            || !SURFACE[1..].contains(&surface)
            || !matches!(origin, "edge" | "upstream" | "unknown")
        {
            return None;
        }
        let status = probes
            .as_ref()
            .and_then(|p| p.rows.get(path))
            .filter(|(at, _)| *at > row.last && *at <= now && now - at < DAY)
            .and_then(|(_, s)| STATUS.iter().position(|v| *v == s))
            .unwrap_or(1);
        if (f.surface == 0 || SURFACE[f.surface] == surface)
            && (f.source == 0 || row.sources[f.source - 1] > 0)
            && (f.status == 0 || f.status == status)
        {
            list.push((path, origin, row, status));
        }
    }
    list.sort_by_key(|(_, _, r, _)| {
        std::cmp::Reverse((
            !f.recent && r.sources[0] > 0,
            if f.recent { r.last } else { r.hits },
            r.last,
        ))
    });
    let pages = list.len().div_ceil(50).max(1);
    let current = f.page.min(pages);
    write!(
        out,
        "<p>Записей {} · страница {current} из {pages}</p>",
        list.len()
    )
    .ok()?;
    out.push_str("<div class=\"table-scroll\"><table><thead><tr><th>Адрес</th><th>Где</th><th>404</th><th>Внутренний источник</th><th>Первый раз</th><th>Последний раз</th><th>Проверка</th></tr></thead><tbody>");
    for (path, origin, row, status) in list.into_iter().skip((current - 1) * 50).take(50) {
        let from = row
            .refs
            .iter()
            .max_by_key(|(_, n)| *n)
            .map_or("—", |(s, _)| s.as_str());
        let title = [
            "",
            "Наблюдение",
            "Снова 404",
            "Доступна",
            "Перенаправление",
            "Нет вывода",
        ][status];
        write!(out,"<tr><td><a href=\"{path}\" rel=\"noreferrer\">{path}</a></td><td>{origin}</td><td>{}</td><td>{from} ({})</td><td>{}</td><td>{}</td><td>{title}</td></tr>",row.hits,row.sources[0],date(row.first),date(row.last)).ok()?;
    }
    out.push_str("</tbody></table></div>");
    for page in [current - 1, current + 1] {
        if page > 0 && page <= pages {
            write!(out,"<a href=\"{BASE}?view=errors&amp;days={}&amp;surface={}&amp;source={}&amp;status={}&amp;sort={}&amp;page={page}\">Страница {page}</a> ",f.days,SURFACE[f.surface],SOURCE[f.source],STATUS[f.status],if f.recent {"recent"}else{"hits"}).ok()?;
        }
    }
    Some(out)
}

pub(super) async fn page(f: Filter) -> String {
    let body = tokio::task::spawn_blocking(move || {
        let dir = Path::new(EXPORT);
        if !dir.try_exists().ok()? {
            return Some("<p>Сбор отключён.</p>".to_owned());
        }
        render(
            read(&dir.join("summary.json"))?,
            read(Path::new("/var/lib/tor-errors/checks/probes.json")),
            f,
            SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs(),
        )
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_else(|| "<p>Сводка временно недоступна.</p>".to_owned());
    format!("<section class=\"section\"><div class=\"container admin-traffic\"><a href=\"{BASE}\">Активность запросов</a><h1>Ошибки страниц</h1>{body}</div></section>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_is_closed_and_reopens_new_errors() {
        let report = serde_json::json!({
            "version":1,"start":86390,"updated":86500,"partial":false,
            "days":{"1":{"eligible":1,"omitted":0,"scanner":0,"invalid":0,"overflow":0,
                "rows":{"/books/2|page|upstream":{"first":86410,"last":86410,"hits":1,"sources":[1,0,0,0],"refs":{"/reader/1":1}}}}}
        });
        let f = filter("view=errors&source=internal&status=observed&page=5000").unwrap();
        let probes = Probes {
            version: 1,
            updated: 86411,
            rows: BTreeMap::from([("/books/2".into(), (86409, "available".into()))]),
            ..Probes::default()
        };
        let html = render(
            serde_json::from_value(report.clone()).unwrap(),
            Some(probes),
            f,
            90000,
        )
        .unwrap();
        assert!(html.contains("Данные устарели") && html.contains("href=\"/books/2\""));
        let bad = report.to_string().replace("/books/2", "/books/2<script>");
        assert!(render(
            serde_json::from_str(&bad).unwrap(),
            None,
            filter("view=errors").unwrap(),
            90000
        )
        .is_none());
        assert!(filter("view=private").is_none());
    }
}
