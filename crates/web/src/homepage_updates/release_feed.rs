//! Expanded HOME-FEED under the existing homepage route; ordinary home stays unchanged.
use super::{card, cover_http, pages, AppState};
use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use std::{collections::HashSet, fmt::Write, time::Duration};
use time::macros::format_description;
use time::OffsetDateTime;
use tor_search::repositories::showcases::{
    PgShowcases, ReleaseDetails, ReleaseFeedCursor, ReleaseFeedFilter, ReleaseFeedPage,
};

pub(super) const HOME_LINK: &str = r#"<div class="container"><a class="ui-button ui-button--ghost ui-button--small" href="/?updates=all">Все обновления</a></div>"#;

#[derive(Clone, Copy)]
pub(super) struct Request {
    filter: ReleaseFeedFilter,
    before: Option<ReleaseFeedCursor>,
}

pub(super) fn request(query: Option<&str>) -> Result<Option<Request>, StatusCode> {
    let query = query.unwrap_or_default();
    if !query.split('&').any(|pair| pair.starts_with("updates=")) {
        return Ok(None);
    }
    let mut filter = None;
    let mut before = None;
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("updates=") {
            if filter.is_some() {
                return Err(StatusCode::BAD_REQUEST);
            }
            filter = Some(ReleaseFeedFilter::parse(value).ok_or(StatusCode::BAD_REQUEST)?);
        } else if let Some(value) = pair.strip_prefix("before=") {
            if before.is_some() {
                return Err(StatusCode::BAD_REQUEST);
            }
            before = Some(ReleaseFeedCursor::parse(value).ok_or(StatusCode::BAD_REQUEST)?);
        }
    }
    Ok(Some(Request {
        filter: filter.ok_or(StatusCode::BAD_REQUEST)?,
        before,
    }))
}

struct Group {
    book: pages::PublicBookCard,
    chapters: Vec<(ReleaseDetails, i64)>,
    reading: bool,
    saved: bool,
}

fn groups(feed: &ReleaseFeedPage) -> Vec<Group> {
    let mut result: Vec<Group> = Vec::new();
    for fact in &feed.facts {
        if let Some(group) = result
            .iter_mut()
            .find(|group| group.book.id == fact.book.id)
        {
            group
                .chapters
                .push((fact.chapter.clone(), fact.released_at_micros));
        } else {
            result.push(Group {
                book: card(fact.book.clone()),
                chapters: vec![(fact.chapter.clone(), fact.released_at_micros)],
                reading: fact.reading,
                saved: fact.saved,
            });
        }
    }
    result
}

pub(super) async fn page(
    state: &AppState,
    digest: Option<[u8; 32]>,
    request: Request,
) -> Result<Response, StatusCode> {
    let catalog = state
        .postgres
        .as_ref()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let repo = PgShowcases::new(catalog.pool()).with_session_digest(digest);
    let feed = tokio::time::timeout(
        Duration::from_millis(750),
        repo.release_feed(request.filter, request.before),
    )
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    .map_err(super::status)?;
    let groups = groups(&feed);
    let cards = groups
        .iter()
        .map(|group| group.book.clone())
        .collect::<Vec<_>>();
    let covers = tokio::time::timeout(
        Duration::from_millis(150),
        cover_http::cover_card_ids(state.covers.as_ref(), &cards),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let mut response = pages::layout(
        "Последние обновления",
        "Последние опубликованные бесплатные главы.",
        &render(request, &feed, &groups, &covers),
    )
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

fn release_datetime(micros: i64) -> Option<String> {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(micros) * 1_000)
        .ok()?
        .format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
        ))
        .ok()
}

fn render(
    request: Request,
    feed: &ReleaseFeedPage,
    groups: &[Group],
    covers: &HashSet<u64>,
) -> String {
    let mut html = String::from(
        r#"<section class="section home-release-section" aria-labelledby="home-feed-title"><div class="container"><div class="home-section-header-row"><h1 id="home-feed-title" class="ui-section-header__title">Последние обновления</h1><a class="ui-button ui-button--ghost ui-button--small" href="/">На главную</a></div><p class="page-description">Первые публикации бесплатных глав. Более ранние главы той же книги могут быть на следующей странице.</p>"#,
    );
    if feed.authenticated {
        html.push_str(r#"<nav class="home-v10-rank-periods" aria-label="Фильтр обновлений">"#);
        for (filter, label) in [
            (ReleaseFeedFilter::All, "Все"),
            (ReleaseFeedFilter::Saved, "Мои книги"),
            (ReleaseFeedFilter::Reading, "Читаю"),
        ] {
            let key = filter.key();
            let current = if filter == request.filter {
                r#" aria-current="page""#
            } else {
                ""
            };
            write!(html, r#"<a href="/?updates={key}"{current}>{label}</a>"#).expect("write link");
        }
        html.push_str("</nav>");
    } else if request.filter != ReleaseFeedFilter::All {
        html.push_str(r#"<p>Для личных обновлений <a href="/login">войдите в аккаунт</a>. <a href="/?updates=all">Все обновления</a></p>"#);
    }
    if groups.is_empty() {
        html.push_str(r#"<p class="ui-empty-state">Нет доступных обновлений.</p>"#);
    } else {
        html.push_str(r#"<div class="home-v10-update-list" data-release-feed>"#);
        for group in groups {
            let id = group.book.id;
            let title = pages::escape_html(&group.book.title);
            let cover = pages::book_card_parts::mini_cover(id, covers.contains(&id));
            let (kind, label) = if group.reading {
                ("reading", "Читаю")
            } else if group.saved {
                ("saved", "В закладках")
            } else {
                ("none", "")
            };
            write!(html, r#"<article class="home-v10-update-row" data-home-feed-book="{id}" data-library-state="{kind}"><a class="home-update-book" href="/books/{id}" aria-label="{title}"><span class="home-update-cover">{cover}</span><strong class="home-update-title">{title}</strong></a><div class="home-update-copy">"#).expect("write book");
            if !label.is_empty() {
                write!(html, r#"<span class="home-update-state">{label}</span>"#)
                    .expect("write state");
            }
            for (chapter, micros) in &group.chapters {
                let chapter_id = chapter.chapter_id;
                let number = pages::escape_html(&chapter.chapter_no);
                let name = pages::escape_html(&chapter.chapter_title);
                let time = pages::escape_html(&chapter.released_utc);
                write!(html, r#"<a class="home-update-chapter" href="/reader/{chapter_id}">Глава {number} · {name}</a>"#).expect("write release");
                if let Some(datetime) = release_datetime(*micros) {
                    write!(html, r#"<time class="home-update-time" datetime="{datetime}" title="{time} UTC">{time} UTC</time>"#).expect("write release time");
                } else {
                    write!(html, r#"<span class="home-update-time">{time} UTC</span>"#)
                        .expect("write absolute fallback");
                }
            }
            html.push_str("</div></article>");
        }
        html.push_str("</div>");
    }
    let key = request.filter.key();
    html.push_str(r#"<nav class="home-v10-rank-periods" aria-label="Страницы обновлений">"#);
    if request.before.is_some() {
        write!(
            html,
            r#"<a href="/?updates={key}">К последним обновлениям</a>"#
        )
        .expect("write latest");
    }
    if let Some(cursor) = feed.next {
        write!(
            html,
            r#"<a href="/?updates={key}&amp;before={}">Ранее</a>"#,
            cursor.token()
        )
        .expect("write cursor");
    }
    html.push_str("</nav></div></section>");
    if !groups.is_empty() {
        html.push_str(r#"<script src="/assets/home-order.js" defer></script>"#);
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_search::{domain::SearchBook, repositories::showcases::ReleaseFeedFact};

    #[test]
    fn request_does_not_change_ordinary_home() {
        assert!(request(Some("rank=week")).unwrap().is_none());
        assert!(request(Some("updates=all")).unwrap().is_some());
        assert!(request(Some("updates=reading&before=42.3.4"))
            .unwrap()
            .is_some());
        for bad in [
            "updates=other",
            "updates=all&updates=saved",
            "updates=all&before=bad",
        ] {
            assert!(request(Some(bad)).is_err());
        }
    }

    #[test]
    fn grouped_native_links_and_states_escape_metadata() {
        let fact = |chapter_id| ReleaseFeedFact {
            book: SearchBook {
                id: 8,
                title: "<book>".into(),
                language: "ru".into(),
                author_name: String::new(),
                genres: Vec::new(),
                tags: Vec::new(),
                fandoms: Vec::new(),
            },
            chapter: ReleaseDetails {
                chapter_id,
                chapter_no: chapter_id.to_string(),
                chapter_title: "<chapter>".into(),
                released_utc: "22.12.2026 10:00".into(),
            },
            released_at_micros: 1_797_933_600_123_456,
            reading: false,
            saved: true,
        };
        let feed = ReleaseFeedPage {
            facts: vec![fact(42), fact(41)],
            next: ReleaseFeedCursor::parse("42.8.41"),
            authenticated: true,
        };
        let request = request(Some("updates=saved")).unwrap().unwrap();
        let html = render(request, &feed, &groups(&feed), &HashSet::new());
        assert_eq!(html.matches("data-home-feed-book=").count(), 1);
        assert!(html.contains("/reader/42"));
        assert!(html.contains("/reader/41"));
        assert!(html.contains("&lt;book&gt;"));
        assert!(html.contains("&lt;chapter&gt;"));
        assert!(!html.contains("<chapter>"));
        assert!(html.contains("В закладках"));
        assert!(html.contains(r#"datetime="2026-12-22T10:00:00.123Z""#));
        assert!(html.contains(r#"title="22.12.2026 10:00 UTC">22.12.2026 10:00 UTC</time>"#));
        assert!(html.contains("updates=saved&amp;before=42.8.41"));
    }
}
