//! Compact home recommendations; keep the canonical feed and feedback controls.
use super::{pages, Runtime};
use crate::pages as html;
use axum::response::Html;
use std::fmt::Write;
use tor_contracts::exposure::{CardObservation, ExposureSurface, ObservationIssuer};
use tor_recommendations::domain::feedback::{book_id, Feed};
use tor_search::repositories::showcases::PgShowcases;

pub(super) async fn panel(
    state: &Runtime,
    feed: &Feed,
    csrf: &str,
    digest: Option<[u8; 32]>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    if feed.items.is_empty() {
        return String::new();
    }
    let ids = feed
        .items
        .iter()
        .filter_map(|item| book_id(&item.book_id).ok())
        .collect::<Vec<_>>();
    let repository = PgShowcases::new(state.accounts.pool().clone()).with_session_digest(digest);
    let metadata = tokio::time::timeout(
        std::time::Duration::from_millis(50),
        repository.home_card_metadata(&ids),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let mut out = format!(
        r#"<section class="section home-rec-section" data-rec-panel data-rec-csrf="{}"><div class="container"><div class="home-group-header"><h2 class="home-group-title">Рекомендации</h2><a href="/me/recommendations">Настройки</a></div><div class="home-shelf__track" tabindex="0" aria-label="Рекомендации">"#,
        html::escape_html(csrf),
    );
    for item in &feed.items {
        let Ok(id) = book_id(&item.book_id) else {
            continue;
        };
        let title = html::escape_html(&item.title);
        let source = html::escape_html(&item.source);
        let cover = html::book_card_parts::mini_home_cover(id, true);
        let observation = crate::flow_exposure::attributes(
            issuer,
            CardObservation {
                book_id: id,
                surface: ExposureSurface::Home,
                editorial: None,
            },
        );
        write!(
            out,
            r#"<article class="book-mini-card book-mini-card--shelf home-rec-card" data-rec-card data-rec-source="{source}"{observation}><a class="book-mini-card__link" data-rec-link data-flow-link href="/books/{id}" aria-label="{title}">{cover}<div class="book-mini-card__body"><h3 class="book-mini-card__title">{title}</h3></div></a>"#
        )
        .expect("write recommendation card");
        if let Some(revision) = item.feedback_revision {
            write!(
                out,
                r#"<details class="home-rec-actions"><summary aria-label="Действия с книгой" title="Действия с книгой">···</summary>{}</details>"#,
                pages::choice_form(&item.book_id, revision, true, csrf)
            )
            .expect("write recommendation actions");
        }
        out.push_str("</article>");
    }
    out.push_str("</div></div></section>");
    crate::homepage_updates::metadata::attach(Html(out), &metadata).0
}
