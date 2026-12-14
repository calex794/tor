//! Request-local home promotion priority, selection and rendering.
use super::{render_cards_with_previews, DisplayRuntime, HOME_STRIP_MARKER, MARKER};
use axum::{http::HeaderMap, response::Html};
use std::time::Duration;
use tokio::time::Instant;
use tor_ads::{
    domain::editorial::{EditorialCard, HomeCard},
    services::editorial::Editorial,
};
use tor_contracts::exposure::{ObservationIssuer, PromotionSlot};

const TOTAL: Duration = Duration::from_millis(400);
const SELECT: Duration = Duration::from_millis(250);
const FALLBACK: Duration = Duration::from_millis(100);

pub(crate) struct HomePriority {
    strip: Vec<HomeCard>,
    featured: Vec<EditorialCard>,
    started: Instant,
    selection_available: bool,
}

impl HomePriority {
    pub(crate) fn reserved(&self) -> Vec<i64> {
        self.strip
            .iter()
            .map(HomeCard::book_id)
            .chain(self.featured.iter().map(|card| card.book_id))
            .collect()
    }
}

pub(crate) struct HomeMarkup {
    strip: String,
    featured: String,
    occupied: Vec<i64>,
}

impl HomeMarkup {
    pub(crate) fn occupied(&self) -> &[i64] {
        &self.occupied
    }

    pub(crate) fn insert(self, html: Html<String>) -> Html<String> {
        Html(
            html.0
                .replacen(HOME_STRIP_MARKER, &self.strip, 1)
                .replacen(MARKER, &self.featured, 1),
        )
    }
}

impl DisplayRuntime {
    /// An actual promoted strip has priority over generic shelves. A merely
    /// organic strip is not reserved early: it must use the remaining books.
    pub(crate) async fn home_priority(&self, headers: &HeaderMap) -> HomePriority {
        let started = Instant::now();
        let mut priority = HomePriority {
            strip: Vec::new(),
            featured: Vec::new(),
            started,
            selection_available: false,
        };
        if !self.enabled {
            return priority;
        }
        let Some(strip) = tokio::time::timeout(SELECT, async {
            if !self
                .store
                .has_live_candidates(PromotionSlot::HomePromoStrip, None)
                .await
                .ok()?
            {
                return Some(Vec::new());
            }
            self.select_home_cards(headers, &[]).await
        })
        .await
        .ok()
        .flatten()
        else {
            // An unavailable hint is not an empty pool. Avoid further attempts
            // against the same dependency within this request.
            return priority;
        };
        if strip.iter().any(HomeCard::is_editorial) {
            priority.selection_available = true;
            priority.strip = strip;
            return priority;
        }
        let budget = TOTAL.saturating_sub(started.elapsed()).min(FALLBACK);
        let Some(featured) = tokio::time::timeout(budget, async {
            if !self
                .store
                .has_live_candidates(PromotionSlot::HomeFeatured, None)
                .await
                .ok()?
            {
                return Some(Vec::new());
            }
            let viewer = self.viewer(headers).await?;
            Editorial::new(&self.store)
                .cards(viewer.as_ref(), PromotionSlot::HomeFeatured, None)
                .await
                .ok()
        })
        .await
        .ok()
        .flatten()
        else {
            return priority;
        };
        priority.featured = featured;
        priority.selection_available = true;
        priority
    }

    /// The second selection receives all reserved IDs before pool limits and
    /// allocation. Never delete cards from an already allocated mixed row.
    pub(crate) async fn complete_home(
        &self,
        headers: &HeaderMap,
        mut priority: HomePriority,
        excluded: &[i64],
        issuer: Option<&dyn ObservationIssuer>,
    ) -> HomeMarkup {
        if !self.enabled || !priority.selection_available {
            return HomeMarkup {
                strip: String::new(),
                featured: String::new(),
                occupied: Vec::new(),
            };
        }
        if priority.strip.is_empty() {
            let budget = Duration::from_millis(325)
                .saturating_sub(priority.started.elapsed())
                .min(SELECT);
            if !budget.is_zero() {
                let strip = tokio::time::timeout(budget, self.select_home_cards(headers, excluded))
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                // A concurrent activation may have happened since the hint.
                // Keep the already reserved fallback rather than render two
                // promotional placements or break the allocated strip.
                if priority.featured.is_empty() || !strip.iter().any(HomeCard::is_editorial) {
                    priority.strip = strip;
                }
            }
        }
        let strip = self
            .render_home_strip(&priority.strip, priority.started, issuer)
            .await;
        let featured = render_cards_with_previews(&priority.featured, &[], issuer);
        HomeMarkup {
            strip,
            featured,
            occupied: priority.reserved(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservations_include_the_actual_strip_separators_and_featured_cards() {
        let priority = HomePriority {
            strip: vec![HomeCard::Organic {
                book_id: 7,
                title: "Separator".into(),
            }],
            featured: vec![EditorialCard {
                campaign_id: 3,
                revision: 1,
                book_id: 9,
                title: "Featured".into(),
                slot: PromotionSlot::HomeFeatured,
            }],
            started: Instant::now(),
            selection_available: true,
        };
        assert_eq!(priority.reserved(), vec![7, 9]);
    }
}
