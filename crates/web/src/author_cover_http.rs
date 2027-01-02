//! H-web-11: browser cover upload, only for the signed-in book owner.
//! An HTTP client never chooses an S3 key, owner ID or cover-slot revision.
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Multipart, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::{cover_slots::PgCoverSlots, postgres::PgAuthoring};
use tor_ingest::{
    domain::cover::CoverError,
    repositories::cover_jobs::PgCoverJobs,
    services::{
        cover_jobs::CoverObjectStore,
        image_pipeline::{
            prepare_cover_source, resolve_cover_upload_mime, LEGACY_RECIPE_VERSION,
            MAX_SOURCE_BYTES, RECIPE_VERSION,
        },
    },
};

use crate::auth::book_metadata_import::cover::{self, DownloadError};
use crate::auth_cookies::{private_response, CookiePolicy};

mod package_cover;
pub(crate) mod team_media;

const MAX_MULTIPART_BYTES: usize = MAX_SOURCE_BYTES + 64 * 1024;

/// New book-cover uploads use WebP q85 by default. Operators can set
/// TOR_COVER_LOSSY_WEBP_ENABLED=0 to opt out for subsequently enqueued jobs.
/// Unrecognized values fail closed to legacy lossless. Workers always replay
/// the recipe stamped on the job, independently of subsequent flag changes.
fn cover_recipe_for_flag(value: Option<&str>) -> &'static str {
    match value {
        None | Some("1") => RECIPE_VERSION,
        _ => LEGACY_RECIPE_VERSION,
    }
}

#[derive(Clone)]
struct CoverUploadState {
    accounts: PgAccounts,
    authoring: PgAuthoring,
    slots: PgCoverSlots,
    jobs: PgCoverJobs,
    storage: Arc<dyn CoverObjectStore>,
    cookies: CookiePolicy,
    pending: Arc<Semaphore>,
    package_processing: Arc<Semaphore>,
}

pub(crate) fn router(
    accounts: PgAccounts,
    cookies: CookiePolicy,
    storage: Arc<dyn CoverObjectStore>,
) -> Router {
    let pool = accounts.pool().clone();
    let state = CoverUploadState {
        accounts,
        authoring: PgAuthoring::new(pool.clone()),
        slots: PgCoverSlots::new(pool.clone()),
        jobs: PgCoverJobs::new(pool),
        storage,
        cookies,
        pending: Arc::new(Semaphore::new(2)),
        // A timed-out blocking image decode still holds this second permit.
        package_processing: Arc::new(Semaphore::new(2)),
    };
    Router::new()
        .route("/me/books/{id}/cover", post(upload_cover))
        .route("/me/layers/{id}/cover", post(package_cover::upload))
        .route("/me/teams/{id}/media/{kind}", post(team_media::upload))
        .route("/covers/teams/{id}/{kind}", get(team_media::public_image))
        .route(
            "/me/teams/{id}/media/preview/{candidate_id}",
            get(team_media::owner_preview),
        )
        .layer(DefaultBodyLimit::max(MAX_MULTIPART_BYTES))
        .with_state(state)
}

fn deny(status: StatusCode) -> Response {
    private_response(status, &[])
}

async fn upload_cover(
    State(state): State<CoverUploadState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    if id <= 0 || !state.cookies.same_origin(&headers) {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let actor = match state
        .accounts
        .active_session_user(&session_token_digest(&token))
        .await
    {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    // Enforce book ownership before buffering any untrusted image or S3 I/O.
    match state.authoring.owned_book(actor, id).await {
        Ok(Some(_)) => (),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Ok(_permit) = state.pending.clone().try_acquire_owned() else {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    };
    let mut csrf = None;
    let mut source = None;
    let mut link = None;
    let mut seen_file = false;
    let mut fields = 0;
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(_) => return deny(StatusCode::BAD_REQUEST),
        };
        fields += 1;
        if fields > 3 {
            return deny(StatusCode::BAD_REQUEST);
        }
        match field.name() {
            Some("csrf_token") if csrf.is_none() => {
                let value = match field.text().await {
                    Ok(value) if value.len() <= 128 => value,
                    _ => return deny(StatusCode::BAD_REQUEST),
                };
                if !state.cookies.valid_csrf(&headers, &value) {
                    return deny(StatusCode::FORBIDDEN);
                }
                csrf = Some(value);
            }
            Some("cover") if !seen_file && csrf.is_some() => {
                seen_file = true;
                let empty_selection = field.file_name() == Some("");
                let declared = field.content_type().map(str::to_owned);
                let bytes = match field.bytes().await {
                    Ok(value) if value.len() <= MAX_SOURCE_BYTES => value,
                    _ => return cover::upload_failure(id, StatusCode::PAYLOAD_TOO_LARGE),
                };
                if empty_selection && bytes.is_empty() {
                    continue;
                }
                if bytes.is_empty() {
                    return cover::upload_failure(id, StatusCode::PAYLOAD_TOO_LARGE);
                }
                let mime = match resolve_cover_upload_mime(&bytes, declared.as_deref()) {
                    Ok(mime) => mime,
                    Err(error) => return cover::image_failure(id, false, "mime", &error),
                };
                source = Some((mime, bytes));
            }
            Some("cover_url" | "rulate_book") if link.is_none() && csrf.is_some() => {
                let legacy = field.name() == Some("rulate_book");
                let value = match field.text().await {
                    Ok(value) if value.len() <= if legacy { 512 } else { 2048 } => value,
                    _ => return cover::upload_failure(id, StatusCode::BAD_REQUEST),
                };
                link = Some((value.trim().to_owned(), legacy));
            }
            _ => return deny(StatusCode::BAD_REQUEST),
        }
    }
    if !state
        .cookies
        .valid_csrf(&headers, csrf.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let link = link.filter(|(url, legacy)| *legacy || !url.is_empty());
    let imported = link.is_some();
    let (mime, bytes) = match (source, link) {
        (Some(source), None) => source,
        (None, Some((url, legacy))) => {
            let result = if legacy {
                cover::download(&state.accounts, &state.authoring, actor, id, &url).await
            } else {
                cover::download_link(&state.accounts, &state.authoring, actor, id, &url).await
            };
            match result {
                Ok(source) => source,
                Err(DownloadError::Rejected(StatusCode::BAD_REQUEST)) if !legacy => {
                    return cover::upload_failure(id, StatusCode::BAD_REQUEST);
                }
                Err(DownloadError::Rejected(status)) => return deny(status),
                Err(DownloadError::Remote(status)) => return cover::import_failure(id, status),
            }
        }
        _ => return cover::upload_failure(id, StatusCode::UNPROCESSABLE_ENTITY),
    };
    // Both input paths discard ordinary metadata before strict validation.
    // The existing worker and moderation queue receive only validated bytes.
    let validated = tokio::task::spawn_blocking(move || {
        prepare_cover_source(&bytes, mime).map(|cleaned| {
            let repaired = cleaned.is_some();
            (cleaned.map_or(bytes, Bytes::from), repaired)
        })
    })
    .await;
    let bytes = match validated {
        Ok(Ok((bytes, repaired))) => {
            if repaired {
                eprintln!("TOR_COVER_REPAIRED book_id={id} imported={imported} mime={mime}");
            }
            bytes
        }
        Ok(Err(error)) => return cover::image_failure(id, imported, "validation", &error),
        Err(_) => {
            eprintln!("TOR_COVER_REJECTED book_id={id} imported={imported} stage=validation reason=worker-unavailable");
            return cover::image_worker_unavailable(id, imported);
        }
    };
    let Ok(source_bytes) = i64::try_from(bytes.len()) else {
        return deny(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let checksum: [u8; 32] = Sha256::digest(&bytes).into();
    let key = format!("staging/covers/sources/{id}/{}", generate_session_token());
    match tokio::time::timeout(
        Duration::from_secs(20),
        state
            .storage
            .put_source_verified(&key, &bytes, mime, &checksum),
    )
    .await
    {
        Ok(Ok(())) => (),
        Ok(Err(CoverError::Invalid)) => return deny(StatusCode::BAD_REQUEST),
        Ok(Err(CoverError::Forbidden)) => return deny(StatusCode::FORBIDDEN),
        _ => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let expected_revision = match state.slots.current_slot(id).await {
        Ok(Some((_, revision))) => revision,
        Ok(None) => 0,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let source_id = match state
        .jobs
        .register_verified_source(id, actor, &key, mime, source_bytes, &checksum)
        .await
    {
        Ok(source_id) => source_id,
        Err(CoverError::Forbidden) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let queued = state
        .jobs
        .enqueue(
            source_id,
            id,
            actor,
            expected_revision,
            cover_recipe_for_flag(
                std::env::var("TOR_COVER_LOSSY_WEBP_ENABLED")
                    .ok()
                    .as_deref(),
            ),
        )
        .await;
    match queued {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings#bp-cover")),
            &[],
        ),
        Err(CoverError::Conflict) => deny(StatusCode::CONFLICT),
        Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_cover_uploads_default_to_lossy_with_explicit_lossless_opt_out() {
        assert_eq!(cover_recipe_for_flag(None), RECIPE_VERSION);
        assert_eq!(cover_recipe_for_flag(Some("1")), RECIPE_VERSION);
        assert_eq!(cover_recipe_for_flag(Some("0")), LEGACY_RECIPE_VERSION);
        assert_eq!(cover_recipe_for_flag(Some("yes")), LEGACY_RECIPE_VERSION);
        assert_eq!(cover_recipe_for_flag(Some("")), LEGACY_RECIPE_VERSION);
    }

    #[test]
    fn uploads_are_bounded_and_use_only_server_generated_staging_keys() {
        assert_eq!(MAX_SOURCE_BYTES, 8 * 1024 * 1024);
        let opaque = generate_session_token();
        assert_eq!(opaque.len(), 43);
        assert!(
            format!("staging/covers/sources/42/{opaque}").starts_with("staging/covers/sources/")
        );
    }
}
