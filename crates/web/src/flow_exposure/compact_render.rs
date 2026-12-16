//! Collect only trusted renderer output, scoped to one opted-in HOME response.
use super::Runtime;
use axum::{extract::Request, http::Method};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tor_contracts::exposure::{CardObservation, ObservationIssuer};
use tor_recommendations::domain::flow_engine::manifest::MAX_CARDS;

const PROOF_PREFIX: &str = " data-flow-proof=\"";

pub(super) struct Roster {
    legacy: Arc<dyn ObservationIssuer>,
    cards: Mutex<Vec<(String, CardObservation)>>,
}

impl ObservationIssuer for Roster {
    fn issue(&self, card: CardObservation) -> Option<String> {
        let proof = self.legacy.issue(card)?;
        let room = self
            .cards
            .lock()
            .ok()
            .filter(|cards| cards.len() <= MAX_CARDS);
        if let Some(mut cards) = room {
            cards.push((proof.clone(), card));
        }
        Some(proof)
    }
}

pub(super) fn begin(state: &Runtime, request: &mut Request) -> Option<Arc<Roster>> {
    let home = request.method() == Method::GET && request.uri().path() == "/";
    if state.compact.is_none() || !home {
        return None;
    }
    let legacy = request
        .extensions()
        .get::<Arc<dyn ObservationIssuer>>()
        .cloned()?;
    let roster = Arc::new(Roster {
        legacy,
        cards: Mutex::default(),
    });
    let issuer: Arc<dyn ObservationIssuer> = roster.clone();
    request.extensions_mut().insert(issuer);
    Some(roster)
}

pub(super) async fn signed_marker(state: &Runtime, roster: &Roster, html: &str) -> Option<String> {
    let source = state.compact.as_ref()?;
    let epoch = state.gate.epoch()?;
    let cards = matching_cards(&roster.cards.lock().ok()?, html)?;
    // No browser marker before the page witness has committed. Opt out on
    // uncertainty, without affecting the legacy script or the page body.
    let tag = tokio::time::timeout(Duration::from_millis(90), source.register(&cards, epoch))
        .await
        .ok()?
        .ok()?;
    Some(format!(
        "<meta name=\"tor-flow-page\" content=\"{}\" data-cards=\"{}\">",
        URL_SAFE_NO_PAD.encode(tag),
        cards.len(),
    ))
}

fn matching_cards(
    candidates: &[(String, CardObservation)],
    html: &str,
) -> Option<Vec<CardObservation>> {
    let mut markers = html.split(PROOF_PREFIX).skip(1);
    if candidates.is_empty() || candidates.len() > MAX_CARDS {
        return None;
    }
    let mut ordered = Vec::with_capacity(candidates.len());
    for (proof, card) in candidates {
        let marker = markers.next()?.split_once('"')?.0;
        if !crate::auth_cookies::valid_token(proof) || marker != proof {
            return None;
        }
        ordered.push(*card);
    }
    markers.next().is_none().then_some(ordered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_contracts::exposure::ExposureSurface;

    fn proof(c: char) -> String {
        std::iter::repeat_n(c, 43).collect()
    }

    fn home_card(book_id: i64) -> CardObservation {
        CardObservation {
            book_id,
            surface: ExposureSurface::Home,
            editorial: None,
        }
    }

    fn html(tokens: &[&str]) -> String {
        tokens
            .iter()
            .map(|token| format!("<article data-flow-proof=\"{token}\"></article>"))
            .collect()
    }

    #[test]
    fn roster_requires_exact_rendered_occurrence_order() {
        let first = proof('A');
        let second = proof('B');
        let c1 = home_card(11);
        let c2 = home_card(22);
        let candidates = [(first.clone(), c1), (second.clone(), c2)];
        assert_eq!(
            matching_cards(&candidates, &html(&[&first, &second])),
            Some(vec![c1, c2])
        );
        assert!(matching_cards(&candidates, &html(&[&second, &first])).is_none());
        assert!(matching_cards(&candidates, &html(&[&first, &first])).is_none());
        assert!(matching_cards(&candidates, &html(&[&first])).is_none());
        assert!(matching_cards(&candidates, &html(&[&first, &second, &first])).is_none());
        assert!(matching_cards(&[], "").is_none());
        let oversized = vec![(first, c1); MAX_CARDS + 1];
        assert!(matching_cards(&oversized, "").is_none());
    }
}
