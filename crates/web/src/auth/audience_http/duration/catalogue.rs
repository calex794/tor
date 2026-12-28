//! Bounded page enrichment; no full-catalogue statistics query.
use super::{escape_html, AudienceState, DurationFilter, DurationReport, DurationView};
use crate::auth::audience_http::render::evidence::encode;
use std::{
    collections::VecDeque,
    fmt::Write,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::{timeout_at, Instant};
use tor_reading::services::audience::ClosedBookEvidenceReport;
use tor_recommendations::repositories::exposure::{
    HomeDiscoverySnapshot, PgExposure, ReadingPresence,
};

pub(super) struct Evidence {
    captured: Instant,
    days: i32,
    ids: Vec<i64>,
    exposure: Option<HomeDiscoverySnapshot>,
    chapters: Option<ClosedBookEvidenceReport>,
}

// Four pages of at most 20 book keys; no titles, roles or reader IDs.
// The outer report permit serializes misses, and every hit follows live
// eligibility selection. Unknown sources remain unknown.
#[derive(Clone, Default)]
pub(in crate::auth::audience_http) struct Cache(Arc<Mutex<VecDeque<Arc<Evidence>>>>);

pub(super) async fn evidence(
    state: &AudienceState,
    days: i32,
    report: &DurationReport,
    deadline: Instant,
) -> Option<Arc<Evidence>> {
    let mut ids: Vec<_> = report.items.iter().map(|r| r.id).collect();
    if ids.is_empty() || ids.len() > 20 {
        return None;
    }
    ids.sort_unstable();
    if let Some(hit) = state.duration.0.lock().ok().and_then(|pages| {
        pages
            .iter()
            .find(|p| {
                p.days == days && p.ids == ids && p.captured.elapsed() < Duration::from_secs(60)
            })
            .cloned()
    }) {
        return Some(hit);
    }
    let captured = Instant::now();
    let pool = state.accounts.pool().clone();
    let store = crate::flow_exposure::configured_read_store(PgExposure::new(pool));
    let exposure = timeout_at(deadline, store.home_discovery_snapshot(&ids))
        .await
        .ok()
        .and_then(Result::ok);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let until = exposure
        .as_ref()
        .map_or(now.div_euclid(3600) * 3600, |p| p.until_epoch);
    let chapters = if Instant::now() < deadline {
        timeout_at(
            deadline,
            state.store.closed_book_evidence(days, until, &ids),
        )
        .await
        .ok()
        .and_then(Result::ok)
    } else {
        None
    };
    let page = Arc::new(Evidence {
        captured,
        days,
        ids,
        exposure,
        chapters,
    });
    if (page.exposure.is_some() || page.chapters.is_some())
        && let Ok(mut pages) = state.duration.0.lock()
    {
        pages.truncate(3);
        pages.push_front(page.clone());
    }
    Some(page)
}

fn name(presence: ReadingPresence) -> &'static str {
    match presence {
        ReadingPresence::All => "all",
        ReadingPresence::Current => "current",
        ReadingPresence::PreviousOnly => "previous",
        ReadingPresence::Unknown => "unknown",
    }
}

pub(super) fn params(filter: &DurationFilter) -> String {
    let mut out = String::new();
    for (key, value) in [
        ("find_id", filter.book_id.map(|n| n.to_string())),
        ("owner_id", filter.owner_id.map(|n| n.to_string())),
        ("q", filter.search.clone()),
        ("genre", filter.genre.clone()),
        ("tag", filter.tag.clone()),
    ] {
        if let Some(value) = value {
            write!(out, "&amp;{key}={}", encode(&value)).expect("String");
        }
    }
    if filter.presence != ReadingPresence::All {
        write!(out, "&amp;presence={}", name(filter.presence)).expect("String");
    }
    if filter.ascending {
        out.push_str("&amp;sort=asc");
    }
    out
}

pub(super) fn filters(body: &mut String, days: i32, view: DurationView, filter: &DurationFilter) {
    let ranked = matches!(view, DurationView::Ranked { .. });
    let mode = if ranked { "duration" } else { "catalog" };
    write!(
        body,
        r#"<form class="author-form audience-books-filters" method="get" action="/odmen/audience/books">
        <input type="hidden" name="view" value="{mode}">
        <input type="hidden" name="days" value="{days}">
        <div><label for="duration-q">Название или автор</label><input id="duration-q" name="q" maxlength="128" value="{}"></div>
        <div><label for="duration-id">ID книги</label><input id="duration-id" name="find_id" type="number" min="1" value="{}"></div>
        <div><label for="duration-owner">ID владельца / переводчика</label><input id="duration-owner" name="owner_id" type="number" min="1" value="{}"></div>
        <div><label for="duration-genre">Жанр</label><input id="duration-genre" name="genre" maxlength="40" value="{}"></div>
        <div><label for="duration-tag">Тег</label><input id="duration-tag" name="tag" maxlength="40" value="{}"></div>"#,
        escape_html(filter.search.as_deref().unwrap_or("")),
        filter.book_id.map_or_else(String::new, |n| n.to_string()),
        filter.owner_id.map_or_else(String::new, |n| n.to_string()),
        escape_html(filter.genre.as_deref().unwrap_or("")),
        escape_html(filter.tag.as_deref().unwrap_or(""))
    )
    .expect("String");
    if ranked {
        body.push_str(r#"<div><label for="duration-sort">Сортировка</label><select id="duration-sort" name="sort">"#);
        for (ascending, label) in [(false, "Больше времени"), (true, "Меньше времени")]
        {
            let value = if ascending { "asc" } else { "desc" };
            let selected = if filter.ascending == ascending {
                " selected"
            } else {
                ""
            };
            write!(
                body,
                r#"<option value="{value}"{selected}>{label}</option>"#
            )
            .expect("String");
        }
    } else {
        body.push_str(r#"<div><label for="duration-presence">Измерения времени</label><select id="duration-presence" name="presence">"#);
        for (presence, label) in [
            (ReadingPresence::All, "Все доступные книги"),
            (ReadingPresence::Current, "Есть время в текущем периоде"),
            (ReadingPresence::PreviousOnly, "Только в предыдущем периоде"),
            (ReadingPresence::Unknown, "Нет измерений в обоих периодах"),
        ] {
            let selected = if filter.presence == presence {
                " selected"
            } else {
                ""
            };
            write!(
                body,
                r#"<option value="{}"{selected}>{label}</option>"#,
                name(presence)
            )
            .expect("String");
        }
    }
    write!(
        body,
        r#"</select></div><p><button class="button" type="submit">Показать</button>
        <a href="?view={mode}&amp;days={days}">Сбросить</a></p></form>"#
    )
    .expect("String");
}

pub(super) fn explain(body: &mut String, evidence: Option<&Evidence>) {
    body.push_str("<p>Сводка выше относится ко всему сайту, а не к фильтру. Показы — только наблюдаемые нерекламные карточки HOME за 24 закрытых часа; начала и завершения — подтверждённые записи по выбранному числу закрытых суток по границе часа, не по календарным дням времени чтения. Отсутствие измерения не означает отсутствие читателей.</p>");
    if let Some(report) = evidence.and_then(|e| e.chapters.as_ref()) {
        write!(
            body,
            "<p>Граница закрытого периода UTC: {}.</p>",
            super::utc(report.until_epoch)
        )
        .expect("String");
    }
    if evidence
        .is_none_or(|e| e.chapters.is_none() || e.exposure.as_ref().is_none_or(|s| !s.healthy))
    {
        body.push_str("<p>Часть источников недоступна или охват не подтверждён. Показаны прочерки, без повторного расчёта.</p>");
    }
}

pub(super) fn cells(body: &mut String, id: i64, evidence: Option<&Evidence>) {
    let views = evidence
        .and_then(|e| e.exposure.as_ref())
        .filter(|s| s.healthy)
        .and_then(|s| s.rows.iter().find(|r| r.book_id == id))
        .and_then(|r| r.observed_views);
    let chapters = evidence
        .and_then(|e| e.chapters.as_ref())
        .and_then(|s| s.rows.iter().find(|r| r.book_id == id))
        .and_then(|r| r.current);
    write!(
        body,
        "<td>{}</td><td>{}</td><td>{}</td>",
        views.map_or_else(|| "—".into(), |n| n.to_string()),
        chapters.map_or_else(|| "—".into(), |c| c.starts.to_string()),
        chapters.map_or_else(|| "—".into(), |c| c.chapter_completions.to_string())
    )
    .expect("String");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_links_preserve_escaped_filter_values() {
        let filter = DurationFilter {
            search: Some("а&\"<".into()),
            owner_id: Some(12),
            presence: ReadingPresence::PreviousOnly,
            ..DurationFilter::default()
        };
        let suffix = params(&filter);
        assert!(suffix.contains("&amp;q=%D0%B0%26%22%3C"));
        assert!(suffix.contains("&amp;owner_id=12"));
        assert!(suffix.contains("&amp;presence=previous"));
    }
}
