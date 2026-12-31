//! One managed, opt-in metadata repair loop plus existing publication hints.
//! This task owns metadata repair and the separately approved sender, not source proofs.
use super::{
    catalog_topic_origin, indexnow_sender, reader_activity::READERS,
    runtime_policy::SeoRuntimePolicy, trusted_origin,
};
use crate::worker_runtime::{self, Outcome, Worker};
use std::time::Duration;
use tokio::task::JoinHandle;
use tor_accounts::repositories::PgAccounts;
use tor_search::{domain::indexnow::IndexNowScope, PgSearch, SearchError};

fn enabled() -> bool {
    std::env::var("TOR_INDEXNOW_ENABLED").as_deref() == Ok("1")
}

pub(super) fn requested() -> bool {
    enabled()
        && SeoRuntimePolicy::from_environment(false).is_ok_and(|policy| policy.chapters)
        && trusted_origin().is_some()
}

fn select_scope(
    policy: SeoRuntimePolicy,
    active: Option<i64>,
    topics: bool,
) -> Result<Option<IndexNowScope>, SearchError> {
    if !policy.books {
        return Ok(None);
    }
    let generation = if policy.chapters {
        Some(active.ok_or(SearchError::Unavailable)?)
    } else {
        None
    };
    IndexNowScope::new(true, generation, topics)
        .map(Some)
        .ok_or(SearchError::Unavailable)
}

pub(super) async fn active_scope(
    search: &PgSearch,
    configured: Option<i64>,
) -> Result<Option<IndexNowScope>, SearchError> {
    if !enabled() || trusted_origin().is_none() {
        return Ok(None);
    }
    let policy = SeoRuntimePolicy::from_environment(false).map_err(|_| SearchError::Invalid)?;
    if !policy.books {
        return Ok(None);
    }
    let active = if policy.chapters {
        let configured = configured.ok_or(SearchError::Unavailable)?;
        Some(
            tokio::time::timeout(Duration::from_secs(2), search.seo_rollout(configured))
                .await
                .map_err(|_| SearchError::Unavailable)??
                .active,
        )
    } else {
        None
    };
    select_scope(policy, active, catalog_topic_origin().is_some())
}

pub(super) async fn publication_hint(
    search: &PgSearch,
    configured: i64,
    chapter_id: u64,
) -> Result<(), SearchError> {
    if let Some(scope) = active_scope(search, Some(configured)).await? {
        search
            .indexnow_reconcile_chapter_hint(scope, chapter_id)
            .await?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Lane {
    Chapter,
    Book,
    Topic,
}

const LANES: [Lane; 3] = [Lane::Chapter, Lane::Book, Lane::Topic];

fn next_lane(scope: IndexNowScope, cursor: &mut usize) -> Option<Lane> {
    for _ in LANES {
        let lane = LANES[*cursor];
        *cursor = (*cursor + 1) % LANES.len();
        let allowed = match lane {
            Lane::Chapter => scope.chapter_generation().is_some(),
            Lane::Book => scope.books_enabled(),
            Lane::Topic => scope.topics_enabled(),
        };
        if allowed {
            return Some(lane);
        }
    }
    None
}

fn observed(changed: i64, withdrawn: i64) -> Outcome {
    if changed > 0 || withdrawn > 0 {
        Outcome::Progress
    } else {
        Outcome::Pending
    }
}

async fn reconcile(
    search: &PgSearch,
    configured: Option<i64>,
    cursor: &mut usize,
) -> Result<Outcome, SearchError> {
    let Some(scope) = active_scope(search, configured).await? else {
        return Ok(Outcome::Idle);
    };
    match next_lane(scope, cursor) {
        Some(Lane::Chapter) => Ok(search
            .indexnow_reconcile_chapters(scope)
            .await?
            .map_or(Outcome::Pending, |r| observed(r.changed, r.withdrawn))),
        Some(Lane::Book) => Ok(search
            .indexnow_reconcile_books(scope)
            .await?
            .map_or(Outcome::Pending, |r| observed(r.changed, r.withdrawn))),
        Some(Lane::Topic) => Ok(search
            .indexnow_reconcile_topics(scope)
            .await?
            .map_or(Outcome::Pending, |r| observed(r.changed, r.withdrawn))),
        None => Ok(Outcome::Idle),
    }
}

/// Use the existing pool and Backgrounds shutdown owner. Book-only scope
/// needs neither S3 nor a render generation. Chapter scope requires actual
/// successful chapter-source bootstrap, not just an environment flag.
/// No task or outbound request is started from a public HTTP handler.
pub async fn start(
    accounts: Option<PgAccounts>,
    chapter_source_ready: bool,
) -> Option<JoinHandle<()>> {
    indexnow_sender::record_unavailable();
    if !enabled() {
        worker_runtime::record_startup(Worker::IndexNow, true, false, false);
        return None;
    }
    let policy = SeoRuntimePolicy::from_environment(false).ok()?;
    let Some(accounts) = accounts.filter(|_| policy.books && trusted_origin().is_some()) else {
        worker_runtime::record_startup(Worker::IndexNow, false, false, false);
        return None;
    };
    let configured = if policy.chapters {
        std::env::var("TOR_CHAPTER_SEO_RENDER_GENERATION")
            .ok()
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|generation| *generation > 0 && chapter_source_ready)
    } else {
        None
    };
    if policy.chapters && configured.is_none() {
        worker_runtime::record_startup(Worker::IndexNow, false, true, false);
        return None;
    }
    let search = PgSearch::new(accounts.pool().clone());
    if !matches!(
        tokio::time::timeout(Duration::from_secs(4), search.indexnow_diagnostics()).await,
        Ok(Ok(_))
    ) {
        worker_runtime::record_startup(Worker::IndexNow, false, true, false);
        return None;
    }
    let sender = indexnow_sender::prepare();
    worker_runtime::started(Worker::IndexNow);
    Some(tokio::spawn(async move {
        let mut cursor = 0;
        let mut last_send = None::<tokio::time::Instant>;
        loop {
            let cycle = worker_runtime::cycle(Worker::IndexNow);
            let outcome = if !search.seo_sweep_has_capacity() || READERS.concurrent() {
                Outcome::Pending
            } else {
                match tokio::time::timeout(
                    Duration::from_secs(4),
                    reconcile(&search, configured, &mut cursor),
                )
                .await
                {
                    Ok(Ok(outcome)) => outcome,
                    Ok(Err(_)) => Outcome::Failure,
                    Err(_) => Outcome::Timeout,
                }
            };
            cycle.finish(outcome);
            if let Some(client) = &sender
                && last_send.is_none_or(|at| at.elapsed() >= Duration::from_secs(30))
            {
                last_send = Some(tokio::time::Instant::now());
                indexnow_sender::tick(&search, configured, client).await;
            }
            // One common repair budget; no additional periodic sweep runs
            // inside chapter_runtime. Publication hints retain their budget.
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_search::domain::indexnow::IndexNowPath;

    fn policy(books: bool, chapters: bool) -> SeoRuntimePolicy {
        SeoRuntimePolicy {
            public_policy: books,
            books,
            chapters,
            preparation: chapters,
        }
    }

    #[test]
    fn book_only_scope_requires_no_render_generation_or_s3() {
        let scope = select_scope(policy(true, false), None, true)
            .unwrap()
            .unwrap();
        assert!(scope.allows(&IndexNowPath::parse("/books/1").unwrap()));
        assert!(scope.allows(&IndexNowPath::parse("/catalog?genre=fantasy").unwrap()));
        assert!(!scope.allows(&IndexNowPath::parse("/reader/1").unwrap()));
        let mut cursor = 0;
        for _ in 0..4 {
            assert_eq!(next_lane(scope, &mut cursor), Some(Lane::Book));
            assert_eq!(next_lane(scope, &mut cursor), Some(Lane::Topic));
        }
        assert!(select_scope(policy(false, false), None, false)
            .unwrap()
            .is_none());
        assert!(select_scope(policy(true, true), None, false).is_err());
    }

    #[test]
    fn full_scope_rotates_once_and_disabled_topic_does_not_duplicate_chapter_work() {
        let full = select_scope(policy(true, true), Some(7), true)
            .unwrap()
            .unwrap();
        let mut cursor = 0;
        for _ in 0..3 {
            for lane in LANES {
                assert_eq!(next_lane(full, &mut cursor), Some(lane));
            }
        }
        let no_topics = select_scope(policy(true, true), Some(7), false)
            .unwrap()
            .unwrap();
        for _ in 0..3 {
            assert_eq!(next_lane(no_topics, &mut cursor), Some(Lane::Chapter));
            assert_eq!(next_lane(no_topics, &mut cursor), Some(Lane::Book));
        }
        assert_eq!(observed(0, 0), Outcome::Pending);
        assert_eq!(observed(0, 1), Outcome::Progress);
    }
}
