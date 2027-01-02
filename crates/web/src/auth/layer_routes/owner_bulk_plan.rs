//! Shared bounded, single-use, session-bound reviewed plans for owner bulk actions.
use crate::{auth_cookies::private_response, pages};
use axum::{http::StatusCode, response::Response};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tor_books::services::{
    authoring::AuthorError,
    owned_book_list::MAX_OWNER_SNAPSHOT_IDS,
};

pub(super) const TTL: Duration = Duration::from_secs(300);
const MAX_PLANS: usize = 128;

#[derive(Debug)]
pub(super) struct Plan<C, R> {
    pub(super) key: String,
    pub(super) actor: i64,
    pub(super) digest: [u8; 32],
    pub(super) created: Instant,
    pub(super) change: C,
    pub(super) changes: Vec<R>,
    pub(super) skipped: usize,
}

pub(in crate::auth) struct ReviewedPlans<C, R>(Arc<Mutex<VecDeque<Plan<C, R>>>>);

impl<C, R> Clone for ReviewedPlans<C, R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<C, R> Default for ReviewedPlans<C, R> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(VecDeque::new())))
    }
}

impl<C, R> ReviewedPlans<C, R> {
    pub(super) fn insert(&self, plan: Plan<C, R>) -> Result<(), AuthorError> {
        let mut plans = self.0.lock().map_err(|_| AuthorError::Unavailable)?;
        plans.retain(|entry| {
            plan.created.saturating_duration_since(entry.created) < TTL
                && !(entry.actor == plan.actor && entry.digest == plan.digest)
        });
        while plans.len() >= MAX_PLANS {
            plans.pop_front();
        }
        plans.push_back(plan);
        Ok(())
    }

    pub(super) fn take(
        &self,
        actor: i64,
        digest: &[u8; 32],
        key: &str,
        now: Instant,
    ) -> Result<Option<Plan<C, R>>, AuthorError> {
        let mut plans = self.0.lock().map_err(|_| AuthorError::Unavailable)?;
        plans.retain(|entry| now.saturating_duration_since(entry.created) < TTL);
        let index = plans
            .iter()
            .position(|entry| entry.actor == actor && &entry.digest == digest && entry.key == key);
        Ok(index.and_then(|index| plans.remove(index)))
    }
}

pub(super) fn parse_ids(raw: &str) -> Option<Vec<i64>> {
    if raw.len() > MAX_OWNER_SNAPSHOT_IDS * 20 {
        return None;
    }
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let ids = raw
        .split(',')
        .map(|part| {
            if part.is_empty() || part.len() > 19 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse::<i64>().ok().filter(|id| *id > 0)
        })
        .collect::<Option<Vec<_>>>()?;
    (ids.len() <= MAX_OWNER_SNAPSHOT_IDS).then_some(ids)
}

pub(super) fn valid_key(key: &str) -> bool {
    key.len() == 43
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn page(title: &str, body: &str, status: StatusCode, cookies: &[String]) -> Response {
    let title_attr = pages::escape_html(title);
    let html = format!(
        r#"<section class="section"><div class="container"><h1>{title_attr}</h1>{body}
<p><a href="/me/books">Вернуться к списку книг</a></p></div></section>"#
    );
    private_response(
        (
            status,
            pages::private_account_layout(title, "Массовые операции с книгами", &html),
        ),
        cookies,
    )
}

