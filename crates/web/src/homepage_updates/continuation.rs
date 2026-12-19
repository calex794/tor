//! Private continuation cards reuse C's exact saved-position and edition checks.
//! This is personal navigation, never a new recommendation impression.
use super::visibility::Visibility;
use crate::{pages, AppState};
use std::collections::HashSet;
use std::fmt::Write;
use tor_accounts::repositories::PgAccounts;
use tor_reading::{repositories::PgReadingProgress, services::progress::ContinueReading};

pub(super) async fn select(
    state: &AppState,
    digest: Option<[u8; 32]>,
    visible: Visibility,
) -> Vec<ContinueReading> {
    if !visible.shows("continue") {
        return Vec::new();
    }
    let (Some(catalog), Some(digest)) = (state.postgres.as_ref(), digest) else {
        return Vec::new();
    };
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let Ok(Some(user_id)) = accounts.active_session_user(&digest).await else {
        return Vec::new();
    };
    let rows = PgReadingProgress::new(pool)
        .continue_reading(user_id)
        .await
        .unwrap_or_default();
    // The existing private library remains authoritative for archived
    // editions and other saved positions. No invented public resume route.
    rows.into_iter()
        .filter(|row| row.book_id > 0 && row.chapter_id > 0)
        .take(6)
        .collect()
}

pub(super) async fn markup(state: &AppState, rows: &[ContinueReading]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let ids = rows
        .iter()
        .filter(|row| !row.archived_saved)
        .filter_map(|row| u64::try_from(row.book_id).ok())
        .collect::<Vec<_>>();
    let covers = if let Some(delivery) = state.covers.as_ref() {
        delivery.available_card_ids(&ids).await.unwrap_or_default()
    } else {
        HashSet::new()
    };
    render(rows, &covers)
}

fn destination(row: &ContinueReading) -> String {
    if row.archived_saved {
        let anchor = if row.block_index > 0 {
            "#saved-resume"
        } else {
            ""
        };
        format!("/me/library/saved/{}{anchor}", row.chapter_id)
    } else {
        let anchor = if row.block_index > 0 {
            format!("#p-{}", row.block_index)
        } else {
            String::new()
        };
        format!("/read/{}{}", row.chapter_id, anchor)
    }
}

fn render(rows: &[ContinueReading], covers: &HashSet<u64>) -> String {
    if rows.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        r#"<section class="section home-continue-section"><div class="container"><div class="home-group-header"><h2 class="home-group-title">Продолжить чтение</h2><a href="/me/library">Моя библиотека</a></div><div class="home-continue-track" tabindex="0" aria-label="Продолжить чтение">"#,
    );
    for row in rows.iter().take(6) {
        let Ok(id) = u64::try_from(row.book_id) else {
            continue;
        };
        if id == 0 || row.chapter_id <= 0 {
            continue;
        }
        let title = pages::escape_html(&row.book_title);
        let chapter = pages::escape_html(&row.chapter_title);
        let cover =
            pages::book_card_parts::mini_cover(id, !row.archived_saved && covers.contains(&id));
        let no = row.chapter_no;
        let href = destination(row);
        write!(
            html,
            r#"<a class="home-continue-card" href="{href}">{cover}<span class="home-continue-copy"><strong>{title}</strong><small>Глава {no} · {chapter}</small><span class="home-group-action">Продолжить</span></span></a>"#
        )
        .expect("write resume card");
    }
    html.push_str("</div></div></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_has_private_links_and_no_discovery_proof() {
        let mut row = ContinueReading {
            book_id: 7,
            book_title: "<name>".into(),
            chapter_id: 12,
            chapter_no: 3,
            chapter_title: "<chapter>".into(),
            block_index: 5,
            archived_saved: false,
        };
        let html = render(&[row.clone()], &HashSet::from([7]));
        assert!(html.contains("/read/12#p-5"));
        assert!(html.contains("&lt;name&gt;"));
        assert!(html.contains("&lt;chapter&gt;"));
        assert!(html.contains("/covers/7/card.webp"));
        assert!(!html.contains("data-flow-proof"));
        row.archived_saved = true;
        let html = render(&[row], &HashSet::from([7]));
        assert!(html.contains("/me/library/saved/12#saved-resume"));
        assert!(!html.contains("/covers/7/card.webp"));
        assert!(render(&[], &HashSet::new()).is_empty());
    }
}
