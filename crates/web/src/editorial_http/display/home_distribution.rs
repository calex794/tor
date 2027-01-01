//! Request-local home promotion priority, selection and rendering.
use super::{
    render_cards_with_previews, DisplayRuntime, HOME_COVER_LOOKUP, HOME_DEADLINE,
    HOME_STRIP_MARKER, MARKER,
};
use crate::ril::home_perf::{self, Outcome, Stage};
use axum::{http::HeaderMap, response::Html};
use std::time::Duration;
use tokio::time::Instant;
use tor_ads::{
    domain::{
        editorial::{EditorialCard, HomeCard},
        home_policy::HomePolicy,
    },
    services::editorial::Editorial,
};
use tor_contracts::exposure::{ObservationIssuer, PromotionSlot};

const SELECT: Duration = Duration::from_millis(250);
const FALLBACK: Duration = Duration::from_millis(100);

pub(crate) struct HomePriority {
    strip: Vec<HomeCard>,
    featured: Vec<EditorialCard>,
    started: Instant,
    policy: Option<HomePolicy>,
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
            policy: None,
        };
        let phase = home_perf::span(Stage::Priority);
        if !self.enabled {
            phase.finish(Outcome::Skipped);
            return priority;
        }
        let Some(policy) = self.load_home_policy().await else {
            phase.finish(Outcome::Unavailable);
            return priority;
        };
        if policy.editorial_limit() == 0 {
            priority.policy = Some(policy);
            phase.finish(Outcome::Skipped);
            return priority;
        }
        let budget = SELECT.saturating_sub(started.elapsed());
        let strip = match tokio::time::timeout(budget, async {
            let hint = home_perf::span(Stage::LiveHint);
            match self
                .store
                .has_live_candidates(PromotionSlot::HomePromoStrip, None)
                .await
            {
                Ok(true) => hint.finish(Outcome::Ok),
                Ok(false) => {
                    hint.finish(Outcome::Empty);
                    return Some(Vec::new());
                }
                Err(_) => {
                    hint.finish(Outcome::Unavailable);
                    return None;
                }
            }
            self.select_home_cards(headers, &[], policy).await
        })
        .await
        {
            Ok(Some(strip)) => strip,
            Ok(None) => {
                // A failed hint is not an empty pool. Do not retry it.
                phase.finish(Outcome::Unavailable);
                return priority;
            }
            Err(_) => {
                phase.finish(Outcome::Timeout);
                return priority;
            }
        };
        if strip.iter().any(HomeCard::is_editorial) {
            priority.policy = Some(policy);
            priority.strip = strip;
            phase.finish(Outcome::Ok);
            return priority;
        }
        let budget = HOME_DEADLINE
            .saturating_sub(HOME_COVER_LOOKUP)
            .saturating_sub(started.elapsed())
            .min(FALLBACK);
        let fallback_phase = home_perf::span(Stage::Featured);
        let featured = match tokio::time::timeout(budget, async {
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
        {
            Ok(Some(featured)) => {
                fallback_phase.finish(if featured.is_empty() {
                    Outcome::Empty
                } else {
                    Outcome::Ok
                });
                featured
            }
            Ok(None) => {
                fallback_phase.finish(Outcome::Unavailable);
                phase.finish(Outcome::Unavailable);
                return priority;
            }
            Err(_) => {
                fallback_phase.finish(Outcome::Timeout);
                phase.finish(Outcome::Timeout);
                return priority;
            }
        };
        priority.policy = Some(policy);
        priority.featured = featured;
        priority
            .featured
            .truncate(policy.editorial_limit() as usize);
        phase.finish(if priority.featured.is_empty() {
            Outcome::Empty
        } else {
            Outcome::Ok
        });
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
        let phase = home_perf::span(Stage::Completion);
        let Some(policy) = priority.policy.filter(|_| self.enabled) else {
            phase.finish(Outcome::Skipped);
            return HomeMarkup {
                strip: String::new(),
                featured: String::new(),
                occupied: Vec::new(),
            };
        };
        let mut outcome = Outcome::Ok;
        if priority.strip.is_empty() {
            let budget = HOME_DEADLINE
                .saturating_sub(HOME_COVER_LOOKUP)
                .saturating_sub(priority.started.elapsed())
                .min(SELECT);
            if !budget.is_zero() {
                let strip = match tokio::time::timeout(
                    budget,
                    self.select_home_cards(headers, excluded, policy),
                )
                .await
                {
                    Ok(Some(strip)) => strip,
                    Ok(None) => {
                        outcome = Outcome::Unavailable;
                        Vec::new()
                    }
                    Err(_) => {
                        outcome = Outcome::Timeout;
                        Vec::new()
                    }
                };
                // A concurrent activation may have happened since the hint.
                // Keep the already reserved fallback rather than render two
                // promotional placements or break the allocated strip.
                if priority.featured.is_empty() || !strip.iter().any(HomeCard::is_editorial) {
                    priority.strip = strip;
                }
            } else {
                outcome = Outcome::Skipped;
            }
        }
        if outcome == Outcome::Ok && priority.strip.is_empty() {
            outcome = Outcome::Empty;
        }
        phase.finish(outcome);
        let render_phase = home_perf::span(Stage::Render);
        let strip = self
            .render_home_strip(&priority.strip, priority.started, issuer)
            .await;
        let featured = render_cards_with_previews(&priority.featured, &[], issuer);
        render_phase.finish(if strip.is_empty() {
            Outcome::Empty
        } else {
            Outcome::Ok
        });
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
            policy: Some(HomePolicy::default()),
        };
        assert_eq!(priority.reserved(), vec![7, 9]);
    }
}
