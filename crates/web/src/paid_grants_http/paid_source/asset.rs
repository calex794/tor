//! Explicit paid image server source on the existing authenticated POST.
//! No default startup attachment, administrator route or bearer fallback.
use super::super::*;
use super::{live_session, ReadRequest};
use axum::Extension;
use tor_contracts::paid_delivery::{ChapterVersionRef, ObjectId, VerifiedAssetSourcePort};
use tor_reading::services::paid_delivery::read_paid_encrypted_asset_source;

pub(in super::super) const IMAGE_ACCEPT: &str = "image/png, image/jpeg, image/webp";

#[derive(Clone)]
pub(in super::super) struct PaidVerifiedAssetSource(Arc<dyn VerifiedAssetSourcePort>);

pub fn with_paid_verified_asset_source(
    app: Router,
    source: Arc<dyn VerifiedAssetSourcePort>,
) -> Router {
    app.layer(Extension(PaidVerifiedAssetSource(source)))
}

fn expected_version(headers: &HeaderMap) -> Option<PositiveId> {
    let all = headers.get_all("x-tor-paid-version-id");
    let mut values = all.iter();
    let version = positive(values.next()?.to_str().ok()?)?;
    values.next().is_none().then_some(version)
}

impl PaidVerifiedAssetSource {
    pub(in super::super) async fn serve(
        &self,
        state: &GrantState,
        session: &str,
        headers: &HeaderMap,
        request: ReadRequest,
        asset: &ObjectId,
    ) -> Response {
        if headers.contains_key(header::RANGE)
            || headers.contains_key(header::IF_RANGE)
            || headers.get_all(header::ACCEPT).iter().count() != 1
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        if crate::public_reader_http::is_speculative_navigation(headers) {
            return deny(StatusCode::FORBIDDEN);
        }
        let Some(version_id) = expected_version(headers) else {
            return deny(StatusCode::UNPROCESSABLE_ENTITY);
        };
        let expected = ChapterVersionRef {
            chapter_id: request.chapter,
            version_id,
        };
        // Existing handler holds its per-actor quota and concurrent permit.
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
            let image = read_paid_encrypted_asset_source(
                (authority, &state.versions, &state.assets, self.0.as_ref()),
                actor,
                expected,
                request.purchase,
                asset,
            )
            .await?;
            live_session(state, &digest, request.actor).await?;
            if !request.layer {
                state
                    .first_direct_grant
                    .record(
                        request.actor,
                        request.chapter,
                        version_id,
                        request.purchase,
                        DirectGrantKind::Asset,
                    )
                    .await?;
            }
            match authority
                .resolve_entitlement(actor, request.chapter, request.purchase)
                .await?
            {
                EntitlementDecision::Allowed { pinned } if pinned == expected => {}
                EntitlementDecision::Allowed { .. } => return Err(DeliveryError::Conflict),
                EntitlementDecision::Denied { .. } => return Err(DeliveryError::Denied),
            }
            live_session(state, &digest, request.actor).await?;
            let metadata = [
                ("x-tor-paid-chapter-id", request.chapter.wire()),
                ("x-tor-paid-version-id", version_id.wire()),
                ("x-tor-paid-object-id", asset.as_str().to_owned()),
            ];
            let mut response = private_response(
                ([(header::CONTENT_TYPE, image.media_type)], image.bytes),
                &[],
            );
            for (name, value) in metadata {
                response.headers_mut().insert(
                    name,
                    HeaderValue::from_str(&value).map_err(|_| DeliveryError::Unavailable)?,
                );
            }
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            );
            response.headers_mut().insert(
                "cross-origin-resource-policy",
                HeaderValue::from_static("same-origin"),
            );
            response.headers_mut().insert(
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            );
            response
                .headers_mut()
                .insert(header::VARY, HeaderValue::from_static("Accept, Cookie"));
            response
                .headers_mut()
                .insert("x-robots-tag", HeaderValue::from_static("noindex"));
            Ok::<_, DeliveryError>(response)
        })
        .await;
        match result {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => deny(status(error)),
            Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
}
