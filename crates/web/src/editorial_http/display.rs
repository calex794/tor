mod home_distribution;
mod home_pacing;
mod home_strip;

use crate::{
    auth_cookies::CookiePolicy,
    pages,
    ril::home_perf::{self, Outcome, Stage},
};
use axum::{http::HeaderMap, response::Html};
use std::{collections::HashSet, fmt::Write as _, sync::Arc, time::Duration};
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_ads::{
    domain::{
        editorial::{EditorialCard, HomeCard, Viewer},
        home_policy::HomePolicy,
    },
    repositories::editorial::PgEditorial,
    services::{editorial::Editorial, home::HomeShelf, home_policy::HomePolicies},
};
use tor_contracts::exposure::{
    CardObservation, EditorialPlacement, ObservationIssuer, PromotionSlot,
};
use tor_reading::repositories::audience::PgAudience;
use tor_recommendations::repositories::{
    exposure::PgFlowEngine, feedback::ShelfCardPreview, PgRecommendations,
};

pub(crate) const MARKER: &str = "<!--EDITORIAL_PROMOTION-->";
pub(crate) const HOME_STRIP_MARKER: &str = "<!--HOME_PROMO_STRIP-->";

const HOME_DEADLINE: Duration = Duration::from_millis(400);
const HOME_COVER_LOOKUP: Duration = Duration::from_millis(75);

fn home_cover_budget(elapsed: Duration) -> Duration {
    HOME_DEADLINE.saturating_sub(elapsed).min(HOME_COVER_LOOKUP)
}

pub(crate) type Issuer = Option<axum::Extension<Arc<dyn ObservationIssuer>>>;
pub(crate) fn issuer(value: &Issuer) -> Option<&dyn ObservationIssuer> {
    value.as_ref().map(|extension| extension.0.as_ref())
}
pub(crate) fn configured(
    catalog: Option<&tor_books::repositories::PgCatalog>,
    control: Option<&crate::book_follow_page::FollowBookControl>,
) -> Option<DisplayRuntime> {
    let catalog = catalog?;
    let authority = control.map(|control| {
        let (accounts, cookies) = control.browser_context();
        (accounts.clone(), cookies.clone())
    });
    // Construct one shared serving cache per router, not one per request.
    // The administrative routes remain on their ordinary repository.
    let store = if std::env::var("TOR_HOME_RANKED_ENABLED").as_deref() == Ok("1") {
        PgEditorial::new_with_ranked_home(catalog.pool())
    } else {
        PgEditorial::new(catalog.pool())
    };
    Some(
        DisplayRuntime::new(store, PgRecommendations::new(catalog.pool()), authority)
            .with_home_pacing(
                crate::flow_exposure::configured_read_store(
                    tor_recommendations::repositories::exposure::PgExposure::new(catalog.pool()),
                ),
                PgFlowEngine::new(catalog.pool()),
                PgAudience::new(catalog.pool()),
            ),
    )
}

pub(crate) async fn book(
    state: &crate::AppState,
    headers: &HeaderMap,
    id: i64,
    html: Html<String>,
    observation: Issuer,
) -> Html<String> {
    if let Some(editorial) = &state.editorial {
        editorial
            .attach(
                headers,
                PromotionSlot::BookDetailRelated,
                Some(id),
                html,
                issuer(&observation),
            )
            .await
    } else {
        html
    }
}

#[derive(Clone)]
pub(crate) struct DisplayRuntime {
    store: PgEditorial,
    previews: PgRecommendations,
    authority: Option<(PgAccounts, CookiePolicy)>,
    enabled: bool,
    home_covers: Option<crate::cover_delivery::CoverDelivery>,
    home_pacing: Option<home_pacing::HomePacingCache>,
}
impl DisplayRuntime {
    pub(crate) fn new(
        store: PgEditorial,
        previews: PgRecommendations,
        authority: Option<(PgAccounts, CookiePolicy)>,
    ) -> Self {
        Self {
            store,
            previews,
            authority,
            enabled: super::enabled(),
            home_covers: None,
            home_pacing: None,
        }
    }

    fn with_home_pacing(
        mut self,
        exposure: tor_recommendations::repositories::exposure::PgExposure,
        flow: PgFlowEngine,
        audience: PgAudience,
    ) -> Self {
        self.home_pacing = Some(home_pacing::HomePacingCache::new(
            self.store.clone(),
            exposure,
            flow,
            audience,
        ));
        self
    }

    pub(crate) fn with_home_covers(
        mut self,
        covers: Option<crate::cover_delivery::CoverDelivery>,
    ) -> Self {
        self.home_covers = covers;
        self
    }

    async fn home_cover_ids(&self, ids: &[u64], budget: Duration) -> HashSet<u64> {
        let Some(delivery) = self.home_covers.as_ref() else {
            return HashSet::new();
        };
        if ids.is_empty() || budget.is_zero() {
            return HashSet::new();
        }
        tokio::time::timeout(budget, delivery.available_card_ids(ids))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    async fn viewer(&self, headers: &HeaderMap) -> Option<Option<Viewer>> {
        let phase = home_perf::span(Stage::Viewer);
        if let Some((accounts, cookies)) = &self.authority
            && let Some(token) = cookies.session_token(headers)
        {
            let session_digest = session_token_digest(&token);
            let actor = match accounts.session_actor(&session_digest).await {
                Ok(Some(actor)) => actor,
                Ok(None) => {
                    phase.finish(Outcome::Empty);
                    return None;
                }
                Err(_) => {
                    phase.finish(Outcome::Unavailable);
                    return None;
                }
            };
            phase.finish(Outcome::Ok);
            return Some(Some(Viewer {
                user_id: actor.actor.user_id.get(),
                session_digest,
            }));
        }
        phase.finish(Outcome::Skipped);
        Some(None)
    }

    async fn load_home_policy(&self) -> Option<HomePolicy> {
        let phase = home_perf::span(Stage::Policy);
        if !super::home_policy_enabled() {
            phase.finish(Outcome::Skipped);
            return Some(HomePolicy::default());
        }
        match tokio::time::timeout(
            Duration::from_millis(40),
            HomePolicies::new(&self.store).current(),
        )
        .await
        {
            Ok(Ok(revision)) => {
                phase.finish(Outcome::Ok);
                Some(revision.policy)
            }
            Ok(Err(_)) => {
                phase.finish(Outcome::Unavailable);
                None
            }
            Err(_) => {
                phase.finish(Outcome::Timeout);
                None
            }
        }
    }

    async fn select_home_cards(
        &self,
        headers: &HeaderMap,
        excluded: &[i64],
        policy: HomePolicy,
    ) -> Option<Vec<HomeCard>> {
        let operation = async {
            let viewer = self.viewer(headers).await?;
            let pacing = self.home_pacing.as_ref().and_then(|cache| cache.snapshot());
            // Optional explicit-ranking read, not a behavioral collector.
            let interests = if let Some(viewer) = &viewer
                && policy.personalization_percent() > 0
            {
                let phase = home_perf::span(Stage::Interests);
                match tokio::time::timeout(
                    Duration::from_millis(40),
                    self.previews
                        .reader_interests(viewer.user_id, &viewer.session_digest),
                )
                .await
                {
                    Ok(Ok(interests)) => {
                        phase.finish(Outcome::Ok);
                        Some(interests)
                    }
                    Ok(Err(_)) => {
                        phase.finish(Outcome::Unavailable);
                        None
                    }
                    Err(_) => {
                        phase.finish(Outcome::Timeout);
                        None
                    }
                }
            } else {
                home_perf::span(Stage::Interests).finish(Outcome::Skipped);
                None
            };
            let phase = home_perf::span(Stage::Cards);
            match HomeShelf::new(&self.store)
                .cards_configured(
                    viewer.as_ref(),
                    pacing.as_deref(),
                    interests.as_ref(),
                    excluded,
                    policy,
                )
                .await
            {
                Ok(cards) => {
                    phase.finish(if cards.is_empty() {
                        Outcome::Empty
                    } else {
                        Outcome::Ok
                    });
                    Some(cards)
                }
                Err(_) => {
                    phase.finish(Outcome::Unavailable);
                    None
                }
            }
        };
        // Leave part of the shared homepage budget for optional cover metadata
        // and the historical lower editorial fallback if the shelf is organic.
        tokio::time::timeout(Duration::from_millis(250), operation)
            .await
            .ok()
            .flatten()
    }

    async fn home_markup(
        &self,
        headers: &HeaderMap,
        issuer: Option<&dyn ObservationIssuer>,
    ) -> String {
        let started = tokio::time::Instant::now();
        let Some(policy) = self.load_home_policy().await else {
            return String::new();
        };
        let cards = self
            .select_home_cards(headers, &[], policy)
            .await
            .unwrap_or_default();
        self.render_home_strip(&cards, started, issuer).await
    }

    async fn render_home_strip(
        &self,
        cards: &[HomeCard],
        started: tokio::time::Instant,
        issuer: Option<&dyn ObservationIssuer>,
    ) -> String {
        if cards.is_empty() {
            return String::new();
        }
        let ids = cards
            .iter()
            .map(HomeCard::book_id)
            .filter_map(|id| u64::try_from(id).ok())
            .collect::<Vec<_>>();
        // Selection may finish at 325 ms; its deadline must not also
        // exhaust the reserved cover lookup window.
        let budget = home_cover_budget(started.elapsed());
        let covers = self.home_cover_ids(&ids, budget).await;
        let markup = home_strip::render(cards, &covers, issuer);
        // This shelf is attached after the main homepage's CDN projection.
        // Project its own approved images as well, using only existing B
        // authority and a bounded optional budget. Keep origin proxy on error.
        let budget = HOME_DEADLINE
            .saturating_sub(started.elapsed())
            .min(Duration::from_millis(50));
        if budget.is_zero()
            || covers.is_empty()
            || std::env::var("TOR_CDN_COVER_HTML_ENABLED").as_deref() != Ok("1")
        {
            return markup;
        }
        let projection = tokio::time::timeout(
            budget,
            crate::cover_http::opt_in_cdn_html(
                self.home_covers.as_ref(),
                Html(markup.clone()),
                &ids,
            ),
        )
        .await;
        match projection {
            Ok(Ok((html, _))) => html.0,
            _ => markup,
        }
    }

    pub(crate) async fn attach(
        &self,
        headers: &HeaderMap,
        slot: PromotionSlot,
        host: Option<i64>,
        html: Html<String>,
        observation: Option<&dyn ObservationIssuer>,
    ) -> Html<String> {
        let marker = if slot == PromotionSlot::HomePromoStrip {
            HOME_STRIP_MARKER
        } else {
            MARKER
        };
        if !self.enabled {
            return Html(html.0.replace(marker, ""));
        }
        if !html.0.contains(marker) {
            return html;
        }
        if slot == PromotionSlot::HomePromoStrip {
            let markup = self.home_markup(headers, observation).await;
            return Html(html.0.replace(marker, &markup));
        }
        let started = tokio::time::Instant::now();
        let operation = async {
            // Empty slots need neither session resolution nor a transaction.
            // Positive hints still require the actual authorized selection.
            if !self.store.has_live_candidates(slot, host).await.ok()? {
                return None;
            }
            // Read the same F-owned, revisioned policy as the organic shelf.
            // Failure or explicit zero suppresses editorial output only.
            let limit = if slot == PromotionSlot::ChapterEndFree {
                usize::from(self.previews.shelf_share_policy().await.ok()?.policy.editorial_limit())
            } else {
                4
            };
            if limit == 0 {
                return None;
            }
            let viewer = self.viewer(headers).await?;
            Editorial::new(&self.store)
                .cards(viewer.as_ref(), slot, host)
                .await
                .ok()
                .map(|mut cards| {
                    cards.truncate(limit);
                    (cards, viewer)
                })
        };
        // The 400 ms reader budget belongs to the core editorial selection.
        // Once eligible cards exist, optional metadata can never erase them.
        let (cards, viewer) = tokio::time::timeout(Duration::from_millis(400), operation)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let remaining = Duration::from_millis(400).saturating_sub(started.elapsed());
        let preview_budget = remaining.min(Duration::from_millis(150));
        let previews = if slot == PromotionSlot::ChapterEndFree
            && !cards.is_empty()
            && !preview_budget.is_zero()
        {
            let ids = cards
                .iter()
                .take(4)
                .map(|card| card.book_id)
                .collect::<Vec<_>>();
            tokio::time::timeout(
                preview_budget,
                self.previews
                    .shelf_card_previews(viewer.as_ref().map(|v| v.user_id), &ids),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        Html(html.0.replace(
            marker,
            &render_cards_with_previews(&cards, &previews, observation),
        ))
    }
}

/// Only a trusted server renderer can ask the shared issuer for an opaque proof.
/// Preview deliberately supplies None; arbitrary HTML data attributes are not read.
pub(super) fn render_cards(
    cards: &[EditorialCard],
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    render_cards_with_previews(cards, &[], issuer)
}

fn render_cards_with_previews(
    cards: &[EditorialCard],
    previews: &[ShelfCardPreview],
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    if cards
        .first()
        .is_some_and(|card| card.slot == PromotionSlot::HomePromoStrip)
    {
        let row = cards
            .iter()
            .take(40)
            .cloned()
            .map(HomeCard::Editorial)
            .collect::<Vec<_>>();
        return home_strip::render(&row, &HashSet::new(), issuer);
    }
    let mut items = String::new();
    for card in cards.iter().take(4) {
        let proof = issuer
            .and_then(|issuer| {
                issuer.issue(CardObservation {
                    book_id: card.book_id,
                    surface: card.slot.surface(),
                    editorial: Some(EditorialPlacement {
                        campaign_id: card.campaign_id,
                        revision: card.revision,
                        slot: card.slot,
                    }),
                })
            })
            .map(|proof| format!(" data-flow-proof=\"{}\"", pages::escape_html(&proof)))
            .unwrap_or_default();
        if card.slot == PromotionSlot::ChapterEndFree {
            let markup = crate::recommendation_http::shelf_card::markup(
                card.book_id,
                &card.title,
                previews
                    .iter()
                    .find(|preview| preview.book_id == card.book_id),
            );
            write!(
                items,
                r#"<article class="book-mini-card book-mini-card--shelf editorial-card" data-editorial-campaign="{}" data-editorial-book="{}"{proof}>{markup}</article>"#,
                card.campaign_id, card.book_id
            )
            .expect("String");
        } else {
            write!(
                items,
                "<article class=\"book-section-card editorial-card\" data-editorial-campaign=\"{}\"{proof}><p class=\"book-section-card__kicker\">Выбор редакции</p><h3 class=\"book-section-card__title\"><a data-flow-link href=\"/books/{}\">{}</a></h3><p>Открыть книгу</p></article>",
                card.campaign_id,
                card.book_id,
                pages::escape_html(&card.title)
            )
            .expect("String");
        }
    }
    if items.is_empty() {
        return items;
    }
    if cards[0].slot == PromotionSlot::ChapterEndFree {
        return format!(
            r#"<section class="section reader-end-shelf editorial-promotion" data-rec-panel aria-label="Рекомендации после главы"><div class="container"><h2>Ещё книги</h2><div class="home-shelf__track" aria-label="Подборка книг">{items}<!--READER_END_ORGANIC_CARDS--></div></div></section>"#
        );
    }
    format!("<section class=\"section editorial-promotion\" aria-label=\"Редакционное продвижение\"><div class=\"container\"><h2>Выбор редакции</h2><div class=\"book-related-grid\">{items}</div></div></section>")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn home_cover_budget_reserves_time_after_selection_without_extending_deadline() {
        let selection_deadline = HOME_DEADLINE - HOME_COVER_LOOKUP;
        assert_eq!(home_cover_budget(Duration::ZERO), HOME_COVER_LOOKUP);
        assert_eq!(home_cover_budget(selection_deadline), HOME_COVER_LOOKUP);
        assert_eq!(
            home_cover_budget(Duration::from_millis(350)),
            Duration::from_millis(50)
        );
        assert_eq!(home_cover_budget(HOME_DEADLINE), Duration::ZERO);
        assert_eq!(home_cover_budget(Duration::from_secs(1)), Duration::ZERO);
    }

    struct Issuer;
    impl ObservationIssuer for Issuer {
        fn issue(&self, card: CardObservation) -> Option<String> {
            assert_eq!(card.editorial.unwrap().slot, PromotionSlot::HomeFeatured);
            Some("proof&safe".into())
        }
    }
    #[test]
    fn chapter_end_editorial_card_is_plain_cover_title_without_source_badge() {
        let cards = vec![EditorialCard {
            campaign_id: 4,
            revision: 2,
            book_id: 9,
            title: "Пробная книга".into(),
            slot: PromotionSlot::ChapterEndFree,
        }];
        let markup = render_cards(&cards, None);
        assert!(markup.contains("<h2>Ещё книги</h2>"));
        assert!(markup.contains("/covers/9/card.webp"));
        assert!(markup.contains("Пробная книга"));
        assert!(!markup.contains("book-mini-card__meta"));
        assert!(!markup.contains("Выбор редакции"));
        assert!(markup.contains("<!--READER_END_ORGANIC_CARDS-->"));
    }
    #[test]
    fn preview_does_not_mint_measurements_and_markup_is_escaped() {
        let cards = vec![EditorialCard {
            campaign_id: 4,
            revision: 2,
            book_id: 9,
            title: "<script>&".into(),
            slot: PromotionSlot::HomeFeatured,
        }];
        let preview = render_cards(&cards, None);
        assert!(!preview.contains("data-flow-proof"));
        assert!(!preview.contains("<script>"));
        assert!(preview.contains("&lt;script&gt;&amp;"));
        assert!(render_cards(&cards, Some(&Issuer)).contains("data-flow-proof=\"proof&amp;safe\""));
    }
}
