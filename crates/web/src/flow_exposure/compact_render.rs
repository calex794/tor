//! Collect only trusted renderer output on the existing public observation surfaces.
use super::Runtime;
use axum::{extract::Request, http::Method};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::{
    collections::HashMap,
    fmt::Write as _,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tor_contracts::exposure::{CardObservation, ExposureSurface, ObservationIssuer};
use tor_recommendations::{
    domain::flow_engine::manifest::MAX_CARDS, repositories::exposure::RegistrationProbe,
};

const PROOF_PREFIX: &str = " data-flow-proof=\"";
// Bounded extra time for the opt-in shadow path to publish its committed witness.
const REGISTRATION_DEADLINE: Duration = Duration::from_millis(180);
// Standalone mode must publish a committed witness, not a legacy fallback.
// Allow a bounded disk flush without retrying an uncertain registration.
const STANDALONE_REGISTRATION_DEADLINE: Duration = Duration::from_millis(350);

pub(super) struct Roster {
    // Request-local lookup only. Never written to the journal or HTML.
    session: Option<[u8; 32]>,
    legacy: Option<Arc<dyn ObservationIssuer>>,
    surfaces: &'static [ExposureSurface],
    cards: Mutex<Vec<(String, CardObservation)>>,
}

impl ObservationIssuer for Roster {
    fn issue(&self, card: CardObservation) -> Option<String> {
        // In standalone mode the proof is a request-local renderer marker,
        // never a persisted legacy ticket or browser credential.
        let proof = match &self.legacy {
            Some(legacy) => legacy.issue(card)?,
            None => tor_recommendations::services::exposure::issue(card).ok()?.0,
        };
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

fn numeric_path(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix).is_some_and(|id| {
        id.parse::<u64>()
            .is_ok_and(|value| value > 0 && value.to_string() == id)
    })
}

fn public_surfaces(path: &str) -> Option<&'static [ExposureSurface]> {
    match path {
        "/" => Some(&[ExposureSurface::Home]),
        "/catalog" => Some(&[ExposureSurface::Catalog, ExposureSurface::Search]),
        path if numeric_path(path, "/books/") => Some(&[ExposureSurface::BookDetail]),
        path if numeric_path(path, "/reader/") => Some(&[ExposureSurface::ReaderEnd]),
        _ => None,
    }
}

pub(super) fn begin(state: &Runtime, request: &mut Request) -> Option<Arc<Roster>> {
    if !state.compact.as_ref()?.cards_enabled || request.method() != Method::GET {
        return None;
    }
    let surfaces = public_surfaces(request.uri().path())?;
    let legacy = if state.compact_only {
        None
    } else {
        Some(
            request
                .extensions()
                .get::<Arc<dyn ObservationIssuer>>()
                .cloned()?,
        )
    };
    let session = if state.compact_only && state.compact.as_ref()?.store().reach_enabled() {
        state
            .cookies
            .session_token(request.headers())
            .map(|token| tor_accounts::services::security::session_token_digest(&token))
    } else {
        None
    };
    let roster = Arc::new(Roster {
        session,
        legacy,
        surfaces,
        cards: Mutex::default(),
    });
    let issuer: Arc<dyn ObservationIssuer> = roster.clone();
    request.extensions_mut().insert(issuer);
    Some(roster)
}

pub(super) async fn signed_marker(state: &Runtime, roster: &Roster, html: &str) -> Option<String> {
    let source = state.compact.as_ref()?;
    let Some(epoch) = state.gate.epoch() else {
        return marker_omitted("epoch_gate", 0);
    };
    let (cards, legacy) = {
        let candidates = roster.cards.lock().ok()?;
        let Some(order) = matching_order(&candidates, html) else {
            return marker_omitted("roster", candidates.len());
        };
        let cards: Vec<_> = order.iter().map(|&i| candidates[i].1).collect();
        let legacy = if state.compact_only {
            None
        } else {
            Some(
                order
                    .iter()
                    .map(|&i| tor_recommendations::services::exposure::digest(&candidates[i].0))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?,
            )
        };
        (cards, legacy)
    };
    if cards
        .iter()
        .any(|card| !roster.surfaces.contains(&card.surface))
    {
        return None;
    }
    // No browser marker before the page witness has committed. Opt out on
    // uncertainty, without affecting the legacy script or the page body.
    let probe = diagnostic_enabled().then(RegistrationProbe::default);
    let pool_before = probe.as_ref().map(|_| source.store().pool_snapshot());
    let deadline = if state.compact_only {
        STANDALONE_REGISTRATION_DEADLINE
    } else {
        REGISTRATION_DEADLINE
    };
    let tag = match tokio::time::timeout(deadline, async {
        // Optional identity never consumes the whole registration budget.
        let actor = match &roster.session {
            Some(digest) => tokio::time::timeout(
                Duration::from_millis(40),
                state.accounts.active_session_user(digest),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .flatten(),
            None => None,
        };
        source
            .register(&cards, legacy.as_deref(), actor, epoch, probe.as_ref())
            .await
    })
    .await
    {
        Ok(Ok(tag)) => tag,
        Ok(Err(error)) => {
            use tor_recommendations::domain::exposure::ExposureError;
            let reason = match error {
                ExposureError::Forbidden => "policy",
                ExposureError::Capacity => "capacity",
                ExposureError::Contended => "contended",
                ExposureError::Unavailable => "unavailable",
                _ => "invalid",
            };
            return marker_omitted(reason, cards.len());
        }
        Err(_) => {
            if let (Some(probe), Some((size_before, idle_before))) = (probe.as_ref(), pool_before) {
                let (size_after, idle_after) = source.store().pool_snapshot();
                eprintln!(
                    "compact registration deadline phase={} pool_size_before={size_before} pool_idle_before={idle_before} pool_size_after={size_after} pool_idle_after={idle_after}",
                    probe.phase()
                );
            }
            return marker_omitted("registration_deadline", cards.len());
        }
    };
    let heartbeat = if source.heartbeat_enabled() {
        " data-heartbeat=\"1\""
    } else {
        ""
    };
    let mode = if state.compact_only {
        " data-mode=\"compact\""
    } else {
        ""
    };
    Some(format!(
        "<meta name=\"tor-flow-page\" content=\"{}\" data-cards=\"{}\"{heartbeat}{mode}>",
        URL_SAFE_NO_PAD.encode(tag),
        cards.len(),
    ))
}

pub(super) fn diagnostic_enabled() -> bool {
    // The normal RIL subscriber deliberately accepts numeric SQLx events only.
    // The disposable CI probe logs fixed labels and counts, never proof bytes.
    static DIAGNOSTIC: OnceLock<bool> = OnceLock::new();
    *DIAGNOSTIC.get_or_init(|| {
        std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("TOR_FLOW_SCALE_DIAGNOSTIC_LOG").as_deref() == Ok("1")
    })
}

fn marker_omitted(reason: &'static str, candidates: usize) -> Option<String> {
    if diagnostic_enabled() {
        eprintln!("compact marker omitted reason={reason} candidates={candidates}");
    }
    None
}

// Match every unique trusted issuance to the final HTML, not the order
// in which independent server-side shelves happened to render.
fn matching_order(candidates: &[(String, CardObservation)], html: &str) -> Option<Vec<usize>> {
    if candidates.is_empty() || candidates.len() > MAX_CARDS {
        return None;
    }
    let mut available = HashMap::with_capacity(candidates.len());
    for (index, (proof, _)) in candidates.iter().enumerate() {
        if !crate::auth_cookies::valid_token(proof)
            || available.insert(proof.as_str(), index).is_some()
        {
            return None;
        }
    }
    let mut order = Vec::with_capacity(candidates.len());
    for tail in html.split(PROOF_PREFIX).skip(1) {
        let marker = tail.split_once('"')?.0;
        order.push(available.remove(marker)?);
    }
    available.is_empty().then_some(order)
}

/// Only called after a complete trusted roster and its witness have committed.
/// Preserve each occurrence ordinal even if the browser reorders home shelves.
pub(super) fn index_markers(html: &str) -> String {
    let mut parts = html.split(PROOF_PREFIX);
    let mut indexed = String::with_capacity(html.len());
    indexed.push_str(parts.next().unwrap_or_default());
    for (index, tail) in parts.enumerate() {
        write!(indexed, " data-flow-index=\"{index}\"{PROOF_PREFIX}{tail}").expect("String");
    }
    indexed
}

/// Remove request-local proofs from standalone responses. Ordinals are
/// exposed only if the corresponding full roster committed successfully.
pub(super) fn standalone_markers(html: &str, committed: bool) -> String {
    let mut parts = html.split(PROOF_PREFIX);
    let mut output = String::with_capacity(html.len());
    output.push_str(parts.next().unwrap_or_default());
    for (index, tail) in parts.enumerate() {
        if let Some((proof, rest)) = tail.split_once('"')
            && crate::auth_cookies::valid_token(proof)
        {
            if committed {
                write!(output, " data-flow-index=\"{index}\"").expect("String");
            }
            output.push_str(rest);
        } else {
            // Preserve unrelated or malformed HTML; never truncate content.
            output.push_str(PROOF_PREFIX);
            output.push_str(tail);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn standalone_does_not_expose_legacy_proofs_or_failed_ordinals() {
        let first = proof('A');
        let second = proof('B');
        let original = html(&[&first, &second]);
        let committed = standalone_markers(&original, true);
        assert_eq!(
            committed,
            "<article data-flow-index=\"0\"></article><article data-flow-index=\"1\"></article>"
        );
        assert_eq!(
            standalone_markers(&original, false),
            "<article></article><article></article>"
        );
        let malformed = "<article data-flow-proof=\"invalid\">text</article>";
        assert_eq!(standalone_markers(malformed, false), malformed);
    }

    #[test]
    fn public_paths_are_exact_and_do_not_admit_private_or_api_routes() {
        assert_eq!(public_surfaces("/"), Some(&[ExposureSurface::Home][..]));
        assert_eq!(
            public_surfaces("/catalog"),
            Some(&[ExposureSurface::Catalog, ExposureSurface::Search][..])
        );
        assert_eq!(
            public_surfaces("/books/42"),
            Some(&[ExposureSurface::BookDetail][..])
        );
        assert_eq!(
            public_surfaces("/reader/42"),
            Some(&[ExposureSurface::ReaderEnd][..])
        );
        for path in [
            "/reader/0",
            "/reader/042",
            "/reader/42/",
            "/reader/42/private",
            "/read/odmen/42",
            "/api/v1/books/42",
            "/library",
        ] {
            assert!(public_surfaces(path).is_none());
        }
    }

    #[test]
    fn roster_matches_unique_proofs_in_final_html_order() {
        let first = proof('A');
        let second = proof('B');
        let c1 = home_card(11);
        let c2 = home_card(22);
        let candidates = [(first.clone(), c1), (second.clone(), c2)];
        assert_eq!(
            matching_order(&candidates, &html(&[&first, &second])),
            Some(vec![0, 1])
        );
        assert_eq!(
            matching_order(&candidates, &html(&[&second, &first])),
            Some(vec![1, 0])
        );
        let indexed = index_markers(&html(&[&second, &first]));
        assert!(indexed.contains(&format!("data-flow-index=\"0\"{PROOF_PREFIX}{second}")));
        assert!(indexed.contains(&format!("data-flow-index=\"1\"{PROOF_PREFIX}{first}")));
        assert!(matching_order(&candidates, &html(&[&first, &first])).is_none());
        assert!(matching_order(&candidates, &html(&[&first])).is_none());
        assert!(matching_order(&candidates, &html(&[&first, &second, &first])).is_none());
        assert!(matching_order(&[], "").is_none());
        let oversized = vec![(first, c1); MAX_CARDS + 1];
        assert!(matching_order(&oversized, "").is_none());
    }
}
