//! One shared background snapshot. Active reading means observed sessions,
//! not unique accounts or a count of open browser tabs.
use crate::{pages, AppState};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tor_books::repositories::PgCatalog;
use tor_contracts::exposure::{CardObservation, ExposureSurface, ObservationIssuer};
use tor_recommendations::repositories::exposure::{PgExposure, PgFlowEngine};
use tor_search::repositories::showcases::PgShowcases;

type Scores = Vec<(u64, u64)>;

#[derive(Default)]
pub(super) struct Cache {
    snapshot: Mutex<Option<(Instant, Scores)>>,
}

pub(super) fn configured(catalog: Option<&PgCatalog>) -> Option<Arc<Cache>> {
    let catalog = catalog?;
    let pool = catalog.pool();
    if !crate::flow_exposure::configured_read_store(PgExposure::new(pool.clone())).compact_reads() {
        return None;
    }
    let cache = Arc::new(Cache::default());
    let weak = Arc::downgrade(&cache);
    let store = PgFlowEngine::new(pool);
    let runtime = tokio::runtime::Handle::try_current().ok()?;
    drop(runtime.spawn(async move {
        loop {
            let Some(cache) = weak.upgrade() else {
                break;
            };
            let result = if store.reading_available().await {
                store.home_active_sessions().await.ok()
            } else {
                None
            };
            if let Ok(mut snapshot) = cache.snapshot.lock() {
                *snapshot = result.map(|rows| (Instant::now(), rows));
            }
            drop(cache);
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    }));
    Some(cache)
}

pub(super) async fn cards(
    state: &AppState,
    digest: Option<[u8; 32]>,
    cache: Option<&Arc<Cache>>,
) -> Vec<(pages::PublicBookCard, u64)> {
    let Some(cache) = cache else {
        return Vec::new();
    };
    let Some(catalog) = state.postgres.as_ref() else {
        return Vec::new();
    };
    let scores = {
        let Ok(snapshot) = cache.snapshot.try_lock() else {
            return Vec::new();
        };
        let Some((published, scores)) = snapshot.as_ref() else {
            return Vec::new();
        };
        if published.elapsed() >= Duration::from_secs(75) {
            return Vec::new();
        }
        scores.clone()
    };
    let ids = scores.iter().map(|&(id, _)| id).collect::<Vec<_>>();
    let books = PgShowcases::new(catalog.pool())
        .with_session_digest(digest)
        .live_ranked_public(&ids, 12)
        .await
        .unwrap_or_default();
    books
        .into_iter()
        .filter_map(|book| {
            let score = scores.iter().find(|&(id, _)| *id == book.id)?.1;
            Some((super::card(book), score))
        })
        .collect()
}

pub(super) fn render(
    rows: &[(pages::PublicBookCard, u64)],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        r#"<section class="home-v10-rank home-v10-active"><h2>Сейчас читают</h2><div class="home-active-track" tabindex="0" aria-label="Активные сеансы чтения">"#,
    );
    for (book, count) in rows {
        let Ok(id) = i64::try_from(book.id) else {
            continue;
        };
        let cover = pages::book_card_parts::mini_home_cover(book.id, covers.contains(&book.id));
        let title = pages::escape_html(&book.title);
        let observation = crate::flow_exposure::attributes(
            issuer,
            CardObservation {
                book_id: id,
                surface: ExposureSurface::Home,
                editorial: None,
            },
        );
        write!(
            html,
            r#"<article class="home-active-card"{observation}><a data-flow-link href="/books/{id}" aria-label="{title}"><span class="home-active-cover">{cover}<span class="home-active-count" title="Активные сеансы за 5 минут">{count}</span></span><strong>{title}</strong></a></article>"#
        )
        .expect("write active reading preview");
    }
    html.push_str("</div><small>Активные сеансы за 5 минут</small></section>");
    html
}
