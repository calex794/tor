//! S349: short free chapter S3 GET grant after current C/PG visibility checks.
//! The scripted reader downloads directly from S3. The no-script document
//! returns verified text so TOR can record the exact edition served.
use crate::{
    auth_cookies::{private_response, CookiePolicy},
    paid_grants_http::valid_reader_s3_origin,
};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Semaphore, SemaphorePermit};
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_commerce::repositories::layer_entitlements::PgLayerChapterEntitlements;
use tor_contracts::paid_delivery::SecretValue;
use tor_reading::repositories::{
    free_open_capture::PgFreeOpenCapture,
    free_s3_ref::{CurrentFreeStorageRef, FreeS3Ref, PgFreeS3Ref},
};
use tor_storage::{
    repositories::free_chapter_s3::S3FreeChapterStore,
    services::free_chapter::{FreeChapterObject, FreeChapterStore},
};

mod encrypted_asset;
mod encrypted_single;
mod encrypted_source;
mod layer_archive;
mod runtime;
mod verified_grant;
pub use runtime::VerifiedReaderRuntime;

pub use encrypted_asset::router as encrypted_asset_source_router;
pub use encrypted_single::{
    router as encrypted_single_router, with_reader as with_encrypted_single_reader,
    with_reader_and_assets as with_encrypted_single_reader_and_assets,
    with_reader_and_source as with_encrypted_single_reader_and_source,
    with_selected_reader_and_assets,
};
pub use layer_archive::{with_encrypted_layer_asset_source, with_encrypted_layer_source};

#[derive(Clone)]
struct FreeGrantState {
    accounts: PgAccounts,
    layer: PgLayerChapterEntitlements,
    references: PgFreeS3Ref,
    opened: PgFreeOpenCapture,
    cookies: CookiePolicy,
    store: S3FreeChapterStore,
    source_slots: Arc<Semaphore>,
    source_waiters: Arc<Semaphore>,
    bucket: String,
    s3_origin: String,
}

impl FreeGrantState {
    // Absorb one extra wave before any access lookup, DB checkout or S3 read.
    // Drop the waiting permit on admission, cancellation or timeout. Archived
    // Layer reads still share the active limit without joining this queue.
    async fn admit_source(&self) -> Option<SemaphorePermit<'_>> {
        if let Ok(slot) = self.source_slots.try_acquire() {
            return Some(slot);
        }
        let _waiting = self.source_waiters.try_acquire().ok()?;
        tokio::time::timeout(Duration::from_millis(250), self.source_slots.acquire())
            .await
            .ok()?
            .ok()
    }
}

/// Keep current policy and placement identity through the provider call.
/// Saved editions retain their independently authenticated pin contract.
#[derive(Clone, Eq, PartialEq)]
enum AuthorizedFree {
    Current(CurrentFreeStorageRef),
    Saved(FreeS3Ref),
}

impl AuthorizedFree {
    fn edition(&self) -> &FreeS3Ref {
        match self {
            Self::Current(current) => &current.edition,
            Self::Saved(saved) => saved,
        }
    }
}

#[derive(Serialize)]
struct FreeGrant {
    schema: &'static str,
    chapter_id: String,
    version_id: String,
    url: SecretValue,
    sha256: String,
    size_bytes: u64,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Lookup {
    mode: Option<String>,
    version_id: Option<i64>,
    format: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfirmedOpen {
    version_id: String,
    sha256: String,
}

/// Public route, not an anonymous object listing. The reader's session is
/// optional only for BASIC public chapters.
pub fn router(
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    store: S3FreeChapterStore,
    bucket: String,
    s3_origin: String,
) -> Result<Router, &'static str> {
    if !valid_reader_s3_origin(&s3_origin) {
        return Err("Invalid TOR_FREE_S3_PUBLIC_ORIGIN");
    }
    // A private historical FREE route is opt-in, independently from the
    // ordinary public S349 grant and the paid Layer reader.
    let archive_enabled = match std::env::var("TOR_LAYER_FREE_ARCHIVE_ENABLED") {
        Ok(value) if value == "1" => true,
        Ok(value) if value == "0" => false,
        Err(std::env::VarError::NotPresent) => false,
        _ => return Err("TOR_LAYER_FREE_ARCHIVE_ENABLED must be 0 or 1"),
    };
    let state = FreeGrantState {
        layer: PgLayerChapterEntitlements::new(accounts.pool().clone()),
        references: PgFreeS3Ref::new(accounts.pool().clone()),
        opened: PgFreeOpenCapture::new(accounts.pool().clone()),
        accounts,
        cookies: CookiePolicy {
            secure,
            origin: public_origin,
        },
        store,
        source_slots: Arc::new(Semaphore::new(16)),
        source_waiters: Arc::new(Semaphore::new(16)),
        bucket,
        s3_origin,
    };
    let mut routes = Router::new()
        .route("/api/v1/chapters/{id}/free-grant", get(grant))
        .route("/api/v1/chapters/{id}/free-open", post(confirm_open));
    if archive_enabled {
        routes = routes
            .route("/read/layer/free/{id}", get(layer_archive::page))
            .route(
                "/api/v1/reader/layer/free/{id}/grant",
                post(layer_archive::grant),
            )
            .route(
                "/api/v1/reader/layer/free/{id}/assets/{version}/{asset}",
                post(layer_archive::asset::image),
            )
            .route("/assets/layer-free-reader.mjs", get(layer_archive::script));
    }
    Ok(routes.with_state(state))
}

async fn grant(
    State(state): State<FreeGrantState>,
    Path(id): Path<i64>,
    Query(query): Query<Lookup>,
    headers: HeaderMap,
    method: Method,
    encrypted_source: Option<axum::Extension<encrypted_source::EncryptedFreeSource>>,
) -> Response {
    if id <= 0 {
        return private_response(StatusCode::NOT_FOUND, &[]);
    }
    let digest = state
        .cookies
        .session_token(&headers)
        .map(|token| session_token_digest(&token));
    let saved = match query.mode.as_deref() {
        None => false,
        Some("saved") => true,
        _ => return private_response(StatusCode::BAD_REQUEST, &[]),
    };
    if saved && query.version_id.is_none_or(|id| id <= 0)
        || !saved && query.version_id.is_some()
        || query.format.as_deref().is_some_and(|s| s != "source")
    {
        return private_response(StatusCode::BAD_REQUEST, &[]);
    }
    let source = query.format.as_deref() == Some("source");
    if !source && state.store.cached_presign_enabled()
        && (method != Method::GET || !state.cookies.same_origin(&headers)
            || crate::public_reader_http::is_speculative_navigation(&headers))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let resolve = || async {
        let result = if saved {
            state
                .references
                .for_saved_session(id, query.version_id.unwrap_or(0), digest.as_ref())
                .await
                .map(|record| record.map(AuthorizedFree::Saved))
        } else {
            state
                .references
                .current_single_session(id, digest.as_ref())
                .await
                .map(|record| {
                    record
                        .filter(|record| source || !record.requires_same_origin)
                        .map(AuthorizedFree::Current)
                })
        };
        result.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
    };
    if source {
        if !state.cookies.same_origin(&headers)
            || crate::public_reader_http::is_speculative_navigation(&headers)
        {
            return private_response(StatusCode::FORBIDDEN, &[]);
        }
        if headers.contains_key(header::RANGE) || headers.contains_key(header::IF_RANGE) {
            return private_response(StatusCode::BAD_REQUEST, &[]);
        }
        let Some(_slot) = state.admit_source().await else {
            return private_response(StatusCode::TOO_MANY_REQUESTS, &[]);
        };
        let _reading = crate::seo_http::reader_activity::READERS.enter();
        // Optional encrypted SINGLE source shares the existing same-origin
        // origin, Range, speculation and concurrency gates. A selected
        // encrypted source error is terminal; only absence permits legacy.
        if let Some(source) = encrypted_source.as_ref() {
            let result = if saved {
                source
                    .0
                    .serve_saved(&state, id, query.version_id.unwrap_or(0), digest.as_ref())
                    .await
            } else {
                source
                    .0
                    .serve_current(&state, id, digest.as_ref(), &method)
                    .await
            };
            match result {
                Ok(Some(response)) => {
                    let edition = response
                        .headers()
                        .get("x-tor-free-version-id")
                        .and_then(|value| value.to_str().ok())
                        .and_then(|value| value.parse::<i64>().ok());
                    return match edition {
                        Some(edition) => reading_delivery(response, edition, digest, saved),
                        None => response,
                    };
                }
                Ok(None) => {}
                Err(status) => return free_response(private_response(status, &[])),
            }
        }
        let (record, bytes) = match verified_grant::issue(resolve, |record| {
            read_source(&state, record.edition().clone())
        })
        .await
        {
            Ok(source) => source,
            Err(status) => return private_response(status, &[]),
        };
        if !saved && method == Method::GET {
            // The restricted scripted reader uses the same source endpoint
            // as no-script navigation. Allow its verified render ACK only
            // after the full source was successfully retrieved and rechecked.
            if matches!(&record, AuthorizedFree::Current(current) if current.requires_same_origin)
                && let Err(status) =
                    issue_open_intent(&state, digest.as_ref(), record.edition(), true).await
            {
                return private_response(status, &[]);
            }
            // Open-policy same-origin SINGLE also needs the existing
            // render ACK intent. Optional analytics must not deny its text.
            if matches!(&record, AuthorizedFree::Current(current) if !current.requires_same_origin)
                && digest.is_some()
            {
                let _ = issue_open_intent(&state, digest.as_ref(), record.edition(), false).await;
            }
            record_served_open(
                &state.accounts,
                &state.opened,
                digest.as_ref(),
                record.edition(),
            )
            .await;
        }
        return reading_delivery(
            free_source_response_with_identity(bytes, record.edition()),
            record.edition().version_id,
            digest,
            saved,
        );
    }
    // Recheck after signing to prevent a stale capability after a hide, age
    // revocation or publication change during the storage call.
    let (authorized, signed) =
        match verified_grant::issue(resolve, |record| sign(&state, record.edition().clone())).await
        {
            Ok(grant) => grant,
            Err(status) => return private_response(status, &[]),
        };
    let record = authorized.edition();
    // A verified signed SINGLE may finish loading after V2 is published.
    // Save an actor/version/SHA permit before releasing the signed URL.
    if !saved
        && method == Method::GET
        && let Err(status) = issue_open_intent(&state, digest.as_ref(), record, false).await
    {
        return private_response(status, &[]);
    }
    if method == Method::GET {
        crate::observability::record_free_direct_grant(false);
    }
    let sha256 = hex::encode(record.sha256);
    let response = Json(FreeGrant {
        schema: "tor.free-s3-grant.v1",
        chapter_id: record.chapter_id.to_string(),
        version_id: record.version_id.to_string(),
        url: signed,
        sha256,
        size_bytes: record.size_bytes,
    });
    reading_delivery(
        free_response(private_response(response, &[])),
        record.version_id,
        digest,
        saved,
    )
}

// A current signed-in read still uses the post-render FREE acknowledgement.
// Saved and anonymous sources have no new-pin acknowledgement.
pub(crate) fn reading_delivery(
    response: Response,
    edition: i64,
    digest: Option<[u8; 32]>,
    saved: bool,
) -> Response {
    use crate::flow_exposure::ReadingSource;
    let source = if saved {
        ReadingSource::Saved
    } else if digest.is_none() {
        ReadingSource::Guest
    } else {
        return response;
    };
    crate::flow_exposure::delivered(response, edition, digest, source)
}

async fn issue_open_intent(
    state: &FreeGrantState,
    digest: Option<&[u8; 32]>,
    edition: &FreeS3Ref,
    require_actor: bool,
) -> Result<(), StatusCode> {
    let actor = match digest {
        Some(digest) => state
            .accounts
            .active_session_user(digest)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?,
        None => None,
    };
    if let Some(actor) = actor {
        state
            .opened
            .issue_intent(
                actor,
                edition.chapter_id,
                edition.version_id,
                edition.sha256,
            )
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
    } else if require_actor {
        Err(StatusCode::UNAUTHORIZED)
    } else {
        Ok(())
    }
}

/// Both same-origin transports return only verified edition metadata.
/// No storage key, provider URL, physical generation or policy is exposed.
pub(crate) fn free_source_response_with_identity(bytes: Vec<u8>, edition: &FreeS3Ref) -> Response {
    free_source_response_with_metadata(
        bytes,
        edition.version_id,
        &edition.sha256,
        edition.size_bytes,
    )
}

fn free_source_response_with_metadata(
    bytes: Vec<u8>,
    version: i64,
    sha256: &[u8; 32],
    size: u64,
) -> Response {
    let mut response = free_source_response(bytes);
    for (key, value) in [
        ("x-tor-free-version-id", version.to_string()),
        ("x-tor-free-sha256", hex::encode(sha256)),
        ("x-tor-free-size", size.to_string()),
    ] {
        let Ok(value) = HeaderValue::from_str(&value) else {
            return private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
        };
        response.headers_mut().insert(key, value);
    }
    response
}

pub(crate) fn free_source_response(bytes: Vec<u8>) -> Response {
    crate::observability::record_free_source_response();
    free_response(private_response(
        ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], bytes),
        &[],
    ))
}

fn free_response(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Cookie"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

pub(crate) async fn record_served_open(
    accounts: &PgAccounts,
    opened: &PgFreeOpenCapture,
    digest: Option<&[u8; 32]>,
    edition: &FreeS3Ref,
) {
    let Some(digest) = digest else { return };
    let result = match accounts.active_session_user(digest).await {
        Ok(Some(actor)) => {
            opened
                .record_for_session(actor, edition.chapter_id, edition.version_id, Some(digest))
                .await
        }
        Ok(None) => Ok(false),
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        tracing::warn!(?error, "exact FREE source open not recorded");
    }
}

/// A FREE S3 shell cannot prove bytes were displayed. The verified browser
/// reports only after a successful GET, byte count, SHA-256 and render.
/// The server rechecks exact active B/C metadata, session, CSRF and age.
/// This never grants access to arbitrary historical revisions.
async fn confirm_open(
    State(state): State<FreeGrantState>,
    Path(chapter): Path<i64>,
    headers: HeaderMap,
    Json(confirm): Json<ConfirmedOpen>,
) -> Response {
    if chapter <= 0
        || !state.cookies.same_origin(&headers)
        || !headers
            .get("x-csrf-token")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|token| state.cookies.valid_csrf(&headers, token))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let version: i64 = match confirm.version_id.parse() {
        Ok(id) if id > 0 => id,
        _ => return private_response(StatusCode::BAD_REQUEST, &[]),
    };
    if confirm.sha256.len() != 64
        || !confirm.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        || confirm.sha256.bytes().any(|byte| byte.is_ascii_uppercase())
    {
        return private_response(StatusCode::BAD_REQUEST, &[]);
    }
    let Some(session) = state.cookies.session_token(&headers) else {
        return private_response(StatusCode::UNAUTHORIZED, &[]);
    };
    let digest = session_token_digest(&session);
    let actor = match state.accounts.active_session_user(&digest).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(StatusCode::UNAUTHORIZED, &[]),
        Err(_) => return private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    };
    // The previous grant is authoritative for a delayed V1 receipt.
    // Checking current publication instead would discard a real V1 open.
    match state
        .opened
        .record_confirmed_for_session(actor, chapter, version, &confirm.sha256, Some(&digest))
        .await
    {
        Ok(true) => {
            let mut response = private_response(StatusCode::NO_CONTENT, &[]);
            response
                .extensions_mut()
                .insert(crate::flow_exposure::ReadingDelivery(
                    crate::flow_exposure::ReadingPage {
                        edition: version,
                        binding: digest,
                    },
                ));
            response
        }
        Ok(false) => private_response(StatusCode::CONFLICT, &[]),
        Err(_) => private_response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
}

fn trusted_object(
    state: &FreeGrantState,
    record: &FreeS3Ref,
) -> Result<FreeChapterObject, StatusCode> {
    if record.bucket != state.bucket {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    FreeChapterObject::from_metadata(
        record.chapter_id,
        record.version_id,
        record.sha256,
        record.size_bytes,
    )
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

async fn sign(state: &FreeGrantState, record: FreeS3Ref) -> Result<SecretValue, StatusCode> {
    let object = trusted_object(state, &record)?;
    let signed = state
        .store
        .presign_verified(&object, Duration::from_secs(90))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    // Never return a signed internal/private endpoint to the browser.
    let raw = serde_json::to_value(&signed).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let url = raw.as_str().ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let parsed = url
        .parse::<Uri>()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let actual = parsed
        .authority()
        .zip(parsed.scheme_str())
        .map(|(authority, scheme)| format!("{scheme}://{authority}"));
    if actual.as_deref() != Some(state.s3_origin.as_str()) {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    if !state
        .references
        .record_single_delivery(&record)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(signed)
}

async fn read_source(state: &FreeGrantState, record: FreeS3Ref) -> Result<Vec<u8>, StatusCode> {
    let object = trusted_object(state, &record)?;
    let bytes = tokio::time::timeout(Duration::from_secs(15), state.store.get_verified(&object))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if !state
        .references
        .record_single_delivery(&record)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(bytes)
}
