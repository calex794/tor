//! DROP-U1c: opt-in HTTP adapter for exact encrypted FREE SINGLE editions.
//! Constructor is explicit; production activation remains a separate gate.
use super::{encrypted_source::EncryptedFreeSource, free_response};
use crate::auth_cookies::{private_response, CookiePolicy};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, Method, StatusCode, Uri},
    response::Response,
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, DeliveryError, GrantedContent, PositiveId, PrivateObjectDeliveryPort,
    SecretValue, SelectedSingleDeliveryPort, VerifiedAssetSourcePort, VerifiedChapterSourcePort,
};
use tor_reading::{
    repositories::{free_open_capture::PgFreeOpenCapture, free_s3_ref::PgFreeS3Ref},
    services::paid_delivery::{
        issue_current_encrypted_free_grant, issue_saved_encrypted_free_grant,
        CurrentEncryptedFreePort, SavedEncryptedFreePort,
    },
};

#[derive(Clone)]
struct CipherState {
    accounts: PgAccounts,
    cookies: CookiePolicy,
    references: PgFreeS3Ref,
    opened: PgFreeOpenCapture,
    storage: Arc<dyn PrivateObjectDeliveryPort>,
    slots: Arc<Semaphore>,
    s3_origin: String,
    allow_saved: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    version_id: i64,
    mode: Option<String>,
}

#[derive(Serialize)]
struct WireGrant {
    schema: &'static str,
    chapter_id: String,
    version_id: String,
    expires_at: String,
    plaintext_sha256: String,
    content: GrantedContent,
}

/// Explicit reader adapter, not a tariff switch or a paid/Layer entitlement.
pub fn router(
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    storage: Arc<dyn PrivateObjectDeliveryPort>,
    s3_origin: String,
) -> Result<Router, &'static str> {
    cipher_router(accounts, secure, public_origin, storage, s3_origin, true)
}

fn cipher_router(
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    storage: Arc<dyn PrivateObjectDeliveryPort>,
    s3_origin: String,
    allow_saved: bool,
) -> Result<Router, &'static str> {
    if !super::valid_reader_s3_origin(&s3_origin) {
        return Err("Invalid encrypted FREE S3 public origin");
    }
    let pool = accounts.pool().clone();
    let state = CipherState {
        accounts,
        cookies: CookiePolicy {
            secure,
            origin: public_origin,
        },
        references: PgFreeS3Ref::new(pool.clone()),
        opened: PgFreeOpenCapture::new(pool),
        storage,
        slots: Arc::new(Semaphore::new(4)),
        s3_origin,
        allow_saved,
    };
    Ok(Router::new()
        .route("/api/v1/chapters/{id}/free-cipher-grant", get(grant))
        .with_state(state))
}

/// Explicit opt-in assembly for a complete reader router with C-08 routes.
/// The normal startup path does not call this until rollout is accepted.
pub fn with_reader(
    app: Router,
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    storage: Arc<dyn PrivateObjectDeliveryPort>,
    s3_origin: String,
) -> Result<Router, &'static str> {
    assemble_reader(
        app,
        accounts,
        secure,
        public_origin,
        storage,
        s3_origin,
        ReaderSources::default(),
    )
}

/// Explicit opt-in assembly with a verified same-origin source for restricted
/// encrypted SINGLE. This does not enable any tariff changes.
pub fn with_reader_and_source(
    app: Router,
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    storage: Arc<dyn PrivateObjectDeliveryPort>,
    s3_origin: String,
    source: Arc<dyn VerifiedChapterSourcePort>,
) -> Result<Router, &'static str> {
    assemble_reader(
        app,
        accounts,
        secure,
        public_origin,
        storage,
        s3_origin,
        ReaderSources {
            text: Some(source),
            assets: None,
        },
    )
}

/// Explicit paired source and image transport for current encrypted editions.
/// No normal startup caller or historical/SEO behavior changes here.
pub fn with_reader_and_assets(
    app: Router,
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    storage: Arc<dyn PrivateObjectDeliveryPort>,
    s3_origin: String,
    sources: (
        Arc<dyn VerifiedChapterSourcePort>,
        Arc<dyn VerifiedAssetSourcePort>,
    ),
) -> Result<Router, &'static str> {
    assemble_reader(
        app,
        accounts,
        secure,
        public_origin,
        storage,
        s3_origin,
        ReaderSources {
            text: Some(sources.0),
            assets: Some(sources.1),
        },
    )
}

/// Selected placement mode: use the same-origin verified source for ALL
/// encrypted editions, including open and saved text-only chapters. Do not
/// mount the encrypted SINGLE bearer grant; legacy FREE routes are unchanged.
pub fn with_selected_reader_and_assets(
    app: Router,
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    sources: (
        Arc<dyn VerifiedChapterSourcePort>,
        Arc<dyn VerifiedAssetSourcePort>,
    ),
) -> Router {
    let (source, assets) = sources;
    let shell = crate::public_reader_http::EncryptedFreeShell::new(
        PgFreeS3Ref::new(accounts.pool().clone()),
        String::new(),
        Some(source.clone()),
        true,
    )
    .selected_only();
    let routes = super::encrypted_asset::router(accounts, secure, public_origin, assets);
    app.merge(crate::instrument_additional_routes(routes))
        .layer(axum::Extension(shell))
        .layer(axum::Extension(EncryptedFreeSource {
            source,
            allow_assets: true,
        }))
}

/// Explicit hybrid assembly. The same guarded G adapter decides placement
/// and signs current FREE SINGLE. Saved/illustrated/restricted FREE keeps
/// the existing verified source, with no browser-selected PACK capability.
pub(super) fn with_hybrid_reader_and_assets(
    app: Router,
    accounts: PgAccounts,
    (secure, public_origin): (bool, String),
    (source, assets): (
        Arc<dyn VerifiedChapterSourcePort>,
        Arc<dyn VerifiedAssetSourcePort>,
    ),
    direct: Arc<dyn SelectedSingleDeliveryPort>,
    s3_origin: String,
) -> Result<Router, &'static str> {
    let grants = cipher_router(
        accounts.clone(),
        secure,
        public_origin.clone(),
        direct.clone(),
        s3_origin.clone(),
        false,
    )?;
    let shell = crate::public_reader_http::EncryptedFreeShell::new(
        PgFreeS3Ref::new(accounts.pool().clone()),
        s3_origin,
        Some(source.clone()),
        true,
    )
    .hybrid(direct);
    let routes = super::encrypted_asset::router(accounts, secure, public_origin, assets);
    Ok(app
        .merge(crate::instrument_additional_routes(routes))
        .merge(crate::instrument_additional_routes(grants))
        .layer(axum::Extension(shell))
        .layer(axum::Extension(EncryptedFreeSource {
            source,
            allow_assets: true,
        })))
}

#[derive(Default)]
struct ReaderSources {
    text: Option<Arc<dyn VerifiedChapterSourcePort>>,
    assets: Option<Arc<dyn VerifiedAssetSourcePort>>,
}

fn assemble_reader(
    app: Router,
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    storage: Arc<dyn PrivateObjectDeliveryPort>,
    s3_origin: String,
    sources: ReaderSources,
) -> Result<Router, &'static str> {
    let allow_assets = sources.assets.is_some();
    let shell = crate::public_reader_http::EncryptedFreeShell::new(
        PgFreeS3Ref::new(accounts.pool().clone()),
        s3_origin.clone(),
        sources.text.clone(),
        allow_assets,
    );
    let app = match sources.assets {
        Some(assets) => app.merge(super::encrypted_asset::router(
            accounts.clone(),
            secure,
            public_origin.clone(),
            assets,
        )),
        None => app,
    };
    let grants = router(accounts, secure, public_origin, storage, s3_origin)?;
    let app = app.merge(grants).layer(axum::Extension(shell));
    Ok(match sources.text {
        Some(source) => app.layer(axum::Extension(EncryptedFreeSource {
            source,
            allow_assets,
        })),
        None => app,
    })
}

fn deny(status: StatusCode) -> Response {
    free_response(private_response(status, &[]))
}

fn error(error: DeliveryError) -> StatusCode {
    // Don't distinguish a missing entitlement from an absent ciphertext.
    match error {
        DeliveryError::Hidden | DeliveryError::Denied => StatusCode::NOT_FOUND,
        DeliveryError::Conflict => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn grant(
    State(state): State<CipherState>,
    Path(chapter): Path<i64>,
    Query(query): Query<Lookup>,
    headers: HeaderMap,
    method: Method,
) -> Response {
    if method != Method::GET
        || !state.cookies.same_origin(&headers)
        || headers.contains_key(header::RANGE)
        || headers.contains_key(header::IF_RANGE)
        || crate::public_reader_http::is_speculative_navigation(&headers)
        || headers
            .get("sec-fetch-site")
            .is_some_and(|site| !matches!(site.to_str(), Ok("same-origin" | "none")))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let (Ok(chapter_id), Ok(version_id)) =
        (PositiveId::new(chapter), PositiveId::new(query.version_id))
    else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let pinned = ChapterVersionRef {
        chapter_id,
        version_id,
    };
    let saved = match query.mode.as_deref() {
        None => false,
        Some("saved") if state.allow_saved => true,
        Some("saved") => return deny(StatusCode::NOT_FOUND),
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let digest = state
        .cookies
        .session_token(&headers)
        .map(|session| session_token_digest(&session));
    let actor = match digest.as_ref() {
        Some(digest) => match state.accounts.active_session_user(digest).await {
            Ok(Some(actor)) => Some(actor),
            Ok(None) => return deny(StatusCode::UNAUTHORIZED),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        },
        None if saved => return deny(StatusCode::UNAUTHORIZED),
        None => None,
    };
    let Ok(_slot) = state.slots.try_acquire() else {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    };
    let result = if saved {
        saved_grant(&state, pinned, digest.as_ref().expect("saved session")).await
    } else {
        current_grant(&state, pinned, digest.as_ref(), actor).await
    };
    match result {
        Ok(wire) => {
            crate::observability::record_free_direct_grant(true);
            super::reading_delivery(
                free_response(private_response(Json(wire), &[])),
                version_id.get(),
                digest,
                saved,
            )
        }
        Err(status) => deny(status),
    }
}

async fn current_grant(
    state: &CipherState,
    pinned: ChapterVersionRef,
    digest: Option<&[u8; 32]>,
    actor: Option<i64>,
) -> Result<WireGrant, StatusCode> {
    let authority = &state.references;
    let initial = authority
        .current_encrypted_free(pinned.chapter_id, digest)
        .await
        .map_err(error)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if initial.pinned != pinned {
        return Err(StatusCode::CONFLICT);
    }
    let grant = issue_current_encrypted_free_grant(
        authority,
        state.storage.as_ref(),
        pinned.chapter_id,
        digest,
    )
    .await
    .map_err(error)?;
    if grant.pinned != pinned || grant.plaintext_sha256 != initial.plaintext_sha256 {
        return Err(StatusCode::CONFLICT);
    }
    if !is_valid_cipher_origin(&grant.content.ciphertext_url, &state.s3_origin) {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    if let Some(actor) = actor {
        state
            .opened
            .issue_intent(
                actor,
                pinned.chapter_id.get(),
                pinned.version_id.get(),
                grant.plaintext_sha256,
            )
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        // Intent is not a pin. Revalidate the session and complete authority
        // after issuing it, before allowing the browser to obtain a DEK.
        let digest = digest.ok_or(StatusCode::UNAUTHORIZED)?;
        if state
            .accounts
            .active_session_user(digest)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            != Some(actor)
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }
    match authority
        .current_encrypted_free(pinned.chapter_id, digest)
        .await
        .map_err(error)?
    {
        Some(current) if current == initial => {}
        Some(_) => return Err(StatusCode::CONFLICT),
        None => return Err(StatusCode::NOT_FOUND),
    }
    Ok(wire(
        pinned,
        grant.plaintext_sha256,
        grant.expires_at,
        grant.content,
    ))
}

async fn saved_grant(
    state: &CipherState,
    pinned: ChapterVersionRef,
    digest: &[u8; 32],
) -> Result<WireGrant, StatusCode> {
    let grant =
        issue_saved_encrypted_free_grant(&state.references, state.storage.as_ref(), pinned, digest)
            .await
            .map_err(error)?;
    if !is_valid_cipher_origin(&grant.content.ciphertext_url, &state.s3_origin) {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    // A saved read must not create another historical open or purchase.
    if state
        .references
        .saved_encrypted_free(pinned, digest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(wire(
        pinned,
        grant.plaintext_sha256,
        grant.expires_at,
        grant.content,
    ))
}

/// G already validates the object key; additionally pin the browser's
/// destination to the operator-configured public S3 origin.
fn is_valid_cipher_origin(signed: &SecretValue, expected: &str) -> bool {
    let Ok(value) = serde_json::to_value(signed) else {
        return false;
    };
    let Some(raw) = value.as_str() else {
        return false;
    };
    let Ok(uri) = raw.parse::<Uri>() else {
        return false;
    };
    let actual = uri
        .authority()
        .zip(uri.scheme_str())
        .map(|(authority, scheme)| format!("{scheme}://{authority}"));
    actual.as_deref() == Some(expected)
}

fn wire(
    pinned: ChapterVersionRef,
    plaintext_sha256: [u8; 32],
    expires_at: String,
    content: GrantedContent,
) -> WireGrant {
    WireGrant {
        schema: "tor.free-encrypted-single-grant.v1",
        chapter_id: pinned.chapter_id.wire(),
        version_id: pinned.version_id.wire(),
        expires_at,
        plaintext_sha256: hex::encode(plaintext_sha256),
        content,
    }
}
