//! Explicit opt-in paid verified source; never an admin or bearer grant.
pub(super) mod asset;
use super::*;
pub use asset::with_paid_verified_asset_source;
use axum::Extension;
use std::fmt::Write as _;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, SelectedCipherPlacement, SelectedSingleDeliveryPort,
    VerifiedChapterSourcePort,
};
use tor_reading::services::paid_delivery::read_paid_encrypted_chapter_source;

#[derive(Clone)]
pub(super) struct PaidVerifiedSource {
    source: Arc<dyn VerifiedChapterSourcePort>,
    direct: Option<Arc<dyn SelectedSingleDeliveryPort>>,
}

pub(super) struct ReadRequest {
    pub actor: PositiveId,
    pub chapter: PositiveId,
    pub purchase: Option<PositiveId>,
    pub layer: bool,
}

/// No production caller. Only shells with this extension request the
/// verified source. Ordinary JSON and administrator grants remain separate.
pub fn with_paid_verified_source(
    app: Router,
    source: Arc<dyn VerifiedChapterSourcePort>,
) -> Router {
    app.layer(Extension(PaidVerifiedSource {
        source,
        direct: None,
    }))
}

#[cfg(feature = "s3-free")]
pub(crate) fn with_paid_hybrid_source(
    app: Router,
    source: Arc<dyn VerifiedChapterSourcePort>,
    direct: Arc<dyn SelectedSingleDeliveryPort>,
) -> Router {
    app.layer(Extension(PaidVerifiedSource {
        source,
        direct: Some(direct),
    }))
}

// Only replace the literal server-authored section prefix. Escaped user
// titles cannot contain this HTML markup. Do not mark administrator pages.
pub(super) fn mark_shell(
    shell: axum::response::Html<String>,
    enabled: bool,
    version: Option<PositiveId>,
) -> Result<axum::response::Html<String>, StatusCode> {
    if !enabled {
        return Ok(shell);
    }
    let prefix = if version.is_some() {
        "<section class=\"section reader-page reader-private reader-paid\" data-paid-chapter-reader"
    } else {
        "<section class=\"section reader-page reader-private reader-paid\"\n               data-layer-chapter-reader"
    };
    if shell.0.matches(prefix).count() != 1 {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let mut replacement = format!("{prefix} data-paid-verified-source=\"1\"");
    if let Some(version) = version {
        write!(replacement, " data-expected-version=\"{}\"", version.get()).expect("String");
    }
    Ok(axum::response::Html(shell.0.replacen(
        prefix,
        &replacement,
        1,
    )))
}

async fn live_session(
    state: &GrantState,
    digest: &[u8; 32],
    actor: PositiveId,
) -> Result<(), DeliveryError> {
    match state.accounts.active_session_user(digest).await {
        Ok(Some(user)) if user == actor.get() => Ok(()),
        Ok(_) => Err(DeliveryError::Unauthenticated),
        Err(_) => Err(DeliveryError::Unavailable),
    }
}

impl PaidVerifiedSource {
    pub(super) fn direct(&self) -> Option<&dyn SelectedSingleDeliveryPort> {
        self.direct.as_deref()
    }

    /// The paid reader has already resolved D's immutable pinned purchase.
    /// This hint contains no capability; the POST independently checks D/B/G.
    pub(super) async fn use_verified_transport(
        &self,
        versions: &dyn ChapterVersionPort,
        pinned: ChapterVersionRef,
    ) -> Result<bool, DeliveryError> {
        let Some(direct) = self.direct() else {
            return Ok(true);
        };
        let encrypted = versions
            .encrypted_chapter(pinned)
            .await?
            .ok_or(DeliveryError::Conflict)?;
        Ok(matches!(
            direct.placement(&encrypted).await?,
            SelectedCipherPlacement::Pack { .. }
        ))
    }

    pub(super) async fn serve(
        &self,
        state: &GrantState,
        session: &str,
        request: ReadRequest,
        images: bool,
    ) -> Response {
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            let authority: &dyn EntitlementPort = if request.layer {
                &state.layer
            } else {
                &state.entitlement
            };
            let actor = Actor {
                user_id: request.actor,
            };
            let digest = session_token_digest(session);
            let verified = read_paid_encrypted_chapter_source(
                authority,
                &state.versions,
                self.source.as_ref(),
                actor,
                request.chapter,
                request.purchase,
            )
            .await?;
            live_session(state, &digest, request.actor).await?;
            if !request.layer {
                state
                    .first_direct_grant
                    .record(
                        request.actor,
                        request.chapter,
                        verified.pinned.version_id,
                        request.purchase,
                        DirectGrantKind::Chapter,
                    )
                    .await?;
            }
            // Same conservative first-exposure boundary as the encrypted
            // grant. If authorization is lost, the receipt may remain but
            // no plaintext is released. Layer creates no purchase fact.
            match authority
                .resolve_entitlement(actor, request.chapter, request.purchase)
                .await?
            {
                EntitlementDecision::Allowed { pinned } if pinned == verified.pinned => {}
                EntitlementDecision::Allowed { .. } => return Err(DeliveryError::Conflict),
                EntitlementDecision::Denied { .. } => return Err(DeliveryError::Denied),
            }
            live_session(state, &digest, request.actor).await?;
            let metadata = [
                ("x-tor-paid-chapter-id", verified.pinned.chapter_id.wire()),
                ("x-tor-paid-version-id", verified.pinned.version_id.wire()),
                ("x-tor-paid-sha256", hex::encode(verified.plaintext_sha256)),
                ("x-tor-paid-size", verified.text.len().to_string()),
            ];
            let mut response = private_response(
                (
                    [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                    verified.text,
                ),
                &[],
            );
            for (name, value) in metadata {
                response.headers_mut().insert(
                    name,
                    HeaderValue::from_str(&value).map_err(|_| DeliveryError::Unavailable)?,
                );
            }
            if images {
                response.headers_mut().insert(
                    "x-tor-paid-assets",
                    HeaderValue::from_static("same-origin-v1"),
                );
            }
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            response.headers_mut().insert(
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            );
            response.headers_mut().insert(
                header::VARY,
                HeaderValue::from_static("Accept, Cookie, X-Tor-Paid-Assets"),
            );
            response
                .headers_mut()
                .insert("x-robots-tag", HeaderValue::from_static("noindex"));
            let provenance = if request.layer {
                crate::flow_exposure::ReadingSource::Layer
            } else {
                crate::flow_exposure::ReadingSource::Purchased
            };
            Ok::<_, DeliveryError>(crate::flow_exposure::delivered(
                response,
                verified.pinned.version_id.get(),
                Some(digest),
                provenance,
            ))
        })
        .await;
        match result {
            Ok(Ok(response)) => {
                crate::observability::record_paid_source_response();
                response
            }
            Ok(Err(error)) => deny(status(error)),
            Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
}
