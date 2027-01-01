//! Optional aggregates from verified exports. No live HTTP or credentials.
use serde::Deserialize;
use std::{fmt::Write, fs::File, io::Read, path::Path};
use tor_search::domain::seo_analytics::Provider;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Coverage {
    provider: Provider,
    origin: String,
    scope: String,
    measured: i64,
    pub sitemap: i64,
    pub indexed: i64,
    previous: Option<Previous>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Previous {
    measured: i64,
    sitemap: i64,
    indexed: i64,
}

pub(super) fn load<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    let path = Path::new("/var/lib/tor-seo/public").join(name);
    if path.canonicalize().ok()? != path || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut data = Vec::new();
    File::open(path)
        .ok()?
        .take(8193)
        .read_to_end(&mut data)
        .ok()?;
    (data.len() <= 8192).then(|| serde_json::from_slice(&data).ok())?
}

pub(super) async fn read(provider: Provider) -> Option<Coverage> {
    tokio::task::spawn_blocking(move || {
        let c: Coverage = load(match provider {
            Provider::Google => "google.json",
            Provider::Yandex => "yandex.json",
        })?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        if c.provider != provider
            || c.origin != "https://pandaolate.ru"
            || c.scope != "chapter-sitemaps"
            || !(now - 14 * 86400..=now).contains(&c.measured)
            || !(0..=100_000_000).contains(&c.sitemap)
            || !(0..=c.sitemap).contains(&c.indexed)
        {
            return None;
        }
        Some(c)
    })
    .await
    .ok()
    .flatten()
}

pub(super) fn coverage(out: &mut String, evidence: Option<&Coverage>, provider: Provider) {
    out.push_str(r#"<h2>Покрытие карт глав</h2><p><a href="/odmen/audience/seo?tab=indexing&amp;provider=google">Google</a> · <a href="/odmen/audience/seo?tab=indexing&amp;provider=yandex">Яндекс</a></p>"#);
    let Some(c) = evidence else {
        write!(out, "<p>Нет свежей выгрузки {} по картам глав. Показы, отправка и посещения не подтверждают индексацию.</p>", provider.key()).unwrap();
        return;
    };
    let Ok(date) = time::OffsetDateTime::from_unix_timestamp(c.measured) else {
        return;
    };
    write!(out, "<p>Источник {} · {} UTC. В sitemap {} · проиндексированы {}. Период отличается от внутреннего обхода.</p>", provider.key(), date.date(), c.sitemap, c.indexed).unwrap();
    if let Some(old) = &c.previous
        && (1..c.measured).contains(&old.measured)
        && (0..=100_000_000).contains(&old.sitemap)
        && (0..=old.sitemap).contains(&old.indexed)
    {
        write!(
            out,
            "<p>Изменения относительно предыдущей выгрузки · в карте {:+}, в индексе {:+}.</p>",
            c.sitemap - old.sitemap,
            c.indexed - old.indexed
        )
        .unwrap();
        if c.sitemap < old.sitemap || c.indexed < old.indexed {
            out.push_str("<p role=alert>Снижение покрытия. Проверьте причины исключения и ошибки страниц.</p>");
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    sha: String,
    chapters: u64,
    baseline_us: u64,
    mixed_us: u64,
    refresh_us: u64,
    stored: u64,
    elapsed_us: u64,
    publication_us: u64,
    mock_us: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutoSample {
    sample: Sample,
    run_id: u64,
    attempt: u64,
    artifact_id: u64,
    measured: i64,
    digest: String,
    soak: Option<Soak>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Soak {
    elapsed_us: u64,
    proofs: u64,
    reader_rounds: u64,
    baseline_toc_p95_us: u64,
    before_toc_p95_us: u64,
    after_toc_p95_us: u64,
    baseline_http_p95_us: u64,
    before_http_p95_us: u64,
    after_http_p95_us: u64,
    publication_before_us: u64,
    publication_after_us: u64,
    killed_connections: u64,
    reconnect_us: u64,
}

impl Soak {
    fn valid(&self) -> bool {
        self.elapsed_us >= 600_000_000
            && self.proofs > 0
            && self.reader_rounds >= 60
            && self.baseline_toc_p95_us > 0
            && self.before_toc_p95_us > 0
            && self.after_toc_p95_us > 0
            && self.baseline_http_p95_us > 0
            && self.before_http_p95_us > 0
            && self.after_http_p95_us > 0
            && self.publication_before_us > 0
            && self.publication_after_us > 0
            && self.killed_connections > 0
            && self.reconnect_us > 0
    }

    fn render(&self, out: &mut String) {
        let rate = self.proofs as f64 * 1e6 / self.elapsed_us as f64;
        write!(out, "<p>10-минутный прогон штатной задачи · {rate:.2} подтверждения/с · {} раундов читательской нагрузки.</p><p>P95 оглавления (без нагрузки / до / после перезапуска): {} / {} / {} мкс. P95 HTTP читалки: {} / {} / {} мкс.</p><p>Новые публикации: {} / {} мкс. Разорвано соединений: {}. Восстановление запроса: {} мкс. Проверен перезапуск задачи, не всего сервера.</p>", self.reader_rounds, self.baseline_toc_p95_us, self.before_toc_p95_us, self.after_toc_p95_us, self.baseline_http_p95_us, self.before_http_p95_us, self.after_http_p95_us, self.publication_before_us, self.publication_after_us, self.killed_connections, self.reconnect_us).unwrap();
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutoHistory {
    checked_at: i64,
    rejected: u64,
    rows: Vec<AutoSample>,
}

fn valid_sample(r: &Sample) -> bool {
    r.sha.len() == 40
        && r.sha.bytes().all(|b| b.is_ascii_hexdigit())
        && r.baseline_us > 0
        && r.mixed_us > 0
        && r.refresh_us > 0
        && (9..=33).contains(&r.stored)
        && r.elapsed_us > 0
        && r.publication_us > 0
        && r.mock_us > 0
}

fn valid_history(history: &AutoHistory, now: i64) -> bool {
    history.checked_at > 0
        && history.checked_at <= now
        && history.rows.len() <= 6
        && history.rows.iter().all(|r| {
            r.run_id > 0
                && r.attempt > 0
                && r.artifact_id > 0
                && (1..=history.checked_at).contains(&r.measured)
                && r.digest
                    .strip_prefix("sha256:")
                    .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                && [200_000, 1_000_000, 5_000_000].contains(&r.sample.chapters)
                && valid_sample(&r.sample)
                && r.soak
                    .as_ref()
                    .is_none_or(|s| r.sample.chapters == 200_000 && s.valid())
        })
        && [200_000, 1_000_000, 5_000_000].into_iter().all(|size| {
            history
                .rows
                .iter()
                .filter(|r| r.sample.chapters == size)
                .count()
                <= 2
        })
}

pub(super) async fn performance(out: &mut String) {
    out.push_str("<h2>Нагрузочные испытания</h2><p>Задержка p95 в микросекундах на изолированном стенде. Сравнение внутри одного размера каталога.</p>");
    let (auto, rows) = tokio::task::spawn_blocking(|| {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        (
            load::<AutoHistory>("capacity-auto/history.json").filter(|h| valid_history(h, now)),
            load::<Vec<Sample>>("capacity.json").unwrap_or_default(),
        )
    })
    .await
    .unwrap_or_default();
    if let Some(h) = &auto {
        if let Ok(date) = time::OffsetDateTime::from_unix_timestamp(h.checked_at) {
            write!(
                out,
                "<p>Автоимпорт GitHub · {} UTC · отклонённых прогонов {}.</p>",
                date.date(),
                h.rejected
            )
            .unwrap();
        }
        if time::OffsetDateTime::now_utc().unix_timestamp() - h.checked_at > 2 * 86400 {
            out.push_str("<p role=alert>Автоимпорт давно не обновлялся.</p>");
        }
    } else {
        out.push_str("<p>Нет подтверждённого автоматического импорта. Возможны ручные замеры.</p>");
    }
    for size in [200_000, 1_000_000, 5_000_000] {
        write!(out, "<h3>{size} глав</h3>").unwrap();
        let verified: Vec<_> = auto
            .iter()
            .flat_map(|h| &h.rows)
            .filter(|r| r.sample.chapters == size)
            .collect();
        let selected: Vec<&Sample> = if let Some(latest) = verified.first() {
            if let Ok(date) = time::OffsetDateTime::from_unix_timestamp(latest.measured) {
                write!(out, "<p>GitHub Actions · {} UTC · <a href=\"https://github.com/calex794/tor/actions/runs/{}\">прогон {}</a>, попытка {}.</p>", date.date(), latest.run_id, latest.run_id, latest.attempt).unwrap();
            }
            if let Some(soak) = &latest.soak {
                soak.render(out);
            }
            verified.iter().map(|r| &r.sample).collect()
        } else {
            let manual: Vec<_> = rows
                .iter()
                .filter(|r| r.chapters == size && valid_sample(r))
                .take(2)
                .collect();
            if !manual.is_empty() {
                out.push_str("<p>Ручной импорт оператора.</p>");
            }
            manual
        };
        let mut samples = selected.into_iter();
        let Some(s) = samples.next() else {
            out.push_str("<p>Нет результатов.</p>");
            continue;
        };
        write!(out, "<p>Сборка {} · оглавление без нагрузки {} · при обновлении {} · подтверждение главы {}.</p>", &s.sha[..12], s.baseline_us, s.mixed_us, s.refresh_us).unwrap();
        if s.elapsed_us > 0 && s.mock_us > 0 {
            let rate = s.stored as f64 * 1e6 / s.elapsed_us as f64;
            let mock = 32e6 / s.mock_us as f64;
            write!(out, "<p>За восемь циклов · {rate:.2} подтверждения/с. Новая публикация · {} мкс. Тестовая отправка 32 URL · {mock:.2} URL/с без межпакетной паузы.</p>", s.publication_us).unwrap();
        }
        if let Some(old) = samples.next() {
            write!(
                out,
                "<p>Предыдущий замер {} · под нагрузкой {} · подтверждение {}.</p>",
                &old.sha[..12],
                old.mixed_us,
                old.refresh_us
            )
            .unwrap();
            if s.mixed_us > old.mixed_us || s.refresh_us > old.refresh_us {
                out.push_str("<p role=alert>Задержка увеличилась. Сверьте ресурсы стенда и повторите замер.</p>");
            }
        }
    }
}
