//! TEAM-04C2: verified private-object transport for independent Team art.
//! Only the repository can select an immutable object; never accept keys from HTTP.
use super::{deny, CoverUploadState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Multipart, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tor_accounts::services::security::{generate_session_token, session_token_digest};
use tor_books::repositories::{
    translation_team_media::{PgTeamMedia, TeamMediaCandidate, TeamMediaKind, TeamMediaUpload},
    translation_teams::{PgTranslationTeams, TeamError},
};
use tor_ingest::services::{
    cover_jobs::CoverObjectStore,
    image_pipeline::{process_team_image, TeamImageKind, MAX_SOURCE_BYTES},
};

fn error(error: TeamError) -> Response {
    deny(match error {
        TeamError::Invalid => StatusCode::BAD_REQUEST,
        TeamError::Missing => StatusCode::NOT_FOUND,
        TeamError::Conflict => StatusCode::CONFLICT,
        TeamError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}

fn image_kind(value: &str) -> Option<(TeamMediaKind, TeamImageKind)> {
    match value {
        "cover" => Some((TeamMediaKind::Cover, TeamImageKind::Cover)),
        "banner" => Some((TeamMediaKind::Banner, TeamImageKind::Banner)),
        _ => None,
    }
}

async fn actor(
    state: &CoverUploadState,
    headers: &HeaderMap,
) -> Result<(i64, [u8; 32]), StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let digest = session_token_digest(&token);
    let actor = state
        .accounts
        .active_session_user(&digest)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok((actor, digest))
}

/// Verify actual downloaded bytes, not just S3 HEAD metadata.
pub(crate) async fn read_verified(
    storage: &dyn CoverObjectStore,
    candidate: &TeamMediaCandidate,
) -> Result<Vec<u8>, StatusCode> {
    let size = usize::try_from(candidate.size_bytes)
        .ok()
        .filter(|size| (1..=MAX_SOURCE_BYTES).contains(size))
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let bytes = tokio::time::timeout(
        Duration::from_secs(10),
        storage.get_bounded(&candidate.storage_key, size),
    )
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let checksum: [u8; 32] = Sha256::digest(&bytes).into();
    if bytes.len() != size
        || checksum.as_slice() != candidate.sha256.as_slice()
        || !bytes.starts_with(b"RIFF")
        || bytes.get(8..12) != Some(b"WEBP")
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(bytes)
}

pub(crate) fn image_response(bytes: Vec<u8>) -> Response {
    // No browser/proxy caching of images that can subsequently be hidden.
    private_response(
        (
            [
                (header::CONTENT_TYPE, "image/webp"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        ),
        &[],
    )
}

pub(super) async fn upload(
    State(state): State<CoverUploadState>,
    Path((id, kind)): Path<(i64, String)>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    if !state.cookies.same_origin(&headers) {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some((kind, recipe)) = image_kind(&kind) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let (actor, digest) = match actor(&state, &headers).await {
        Ok(identity) => identity,
        Err(status) => return deny(status),
    };
    let repo = PgTeamMedia::new(state.accounts.pool().clone());
    // Ownership and live session before consuming any untrusted file.
    if let Err(failure) = repo.check_upload(actor, &digest, id).await {
        return error(failure);
    }
    let Ok(_upload_permit) = state.pending.clone().try_acquire_owned() else {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    };
    let Ok(processing_permit) = state.package_processing.clone().try_acquire_owned() else {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    };
    let mut csrf = false;
    let mut image = None;
    let mut fields = 0;
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(_) => return deny(StatusCode::BAD_REQUEST),
        };
        fields += 1;
        if fields > 2 {
            return deny(StatusCode::BAD_REQUEST);
        }
        match field.name() {
            Some("csrf_token") if !csrf => {
                let value = match field.text().await {
                    Ok(value) if value.len() <= 128 => value,
                    _ => return deny(StatusCode::BAD_REQUEST),
                };
                if !state.cookies.valid_csrf(&headers, &value) {
                    return deny(StatusCode::FORBIDDEN);
                }
                csrf = true;
            }
            Some("image") if csrf && image.is_none() => {
                let mime = match field.content_type() {
                    Some("image/jpeg") => "image/jpeg",
                    Some("image/png") => "image/png",
                    Some("image/webp") => "image/webp",
                    _ => return deny(StatusCode::UNSUPPORTED_MEDIA_TYPE),
                };
                let bytes = match field.bytes().await {
                    Ok(bytes) if !bytes.is_empty() && bytes.len() <= MAX_SOURCE_BYTES => bytes,
                    _ => return deny(StatusCode::PAYLOAD_TOO_LARGE),
                };
                image = Some((mime, bytes));
            }
            _ => return deny(StatusCode::BAD_REQUEST),
        }
    }
    if !csrf {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some((mime, bytes)) = image else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let processed = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::task::spawn_blocking(move || {
            // A timed-out decode retains its permit until the blocking task ends.
            let _processing_permit = processing_permit;
            process_team_image(&bytes, mime, recipe)
        }),
    )
    .await;
    let image = match processed {
        Ok(Ok(Ok(image))) => image,
        _ => return deny(StatusCode::UNSUPPORTED_MEDIA_TYPE),
    };
    let nonce = generate_session_token();
    let sha256: [u8; 32] = Sha256::digest(&image.bytes).into();
    let Ok(size_bytes) = i64::try_from(image.bytes.len()) else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let upload = TeamMediaUpload {
        nonce: &nonce,
        sha256,
        size_bytes,
    };
    let candidate = match repo.reserve(actor, &digest, id, kind, &upload).await {
        Ok(candidate) => candidate,
        Err(failure) => return error(failure),
    };
    let verified = tokio::time::timeout(Duration::from_secs(20), async {
        state
            .storage
            .put_verified(&candidate.storage_key, &image.bytes)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if !state
            .storage
            .exists_verified(&candidate.storage_key, &sha256, size_bytes)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        read_verified(state.storage.as_ref(), &candidate).await?;
        Ok::<(), StatusCode>(())
    })
    .await;
    let ready = matches!(verified, Ok(Ok(())));
    // A revoked session, stale candidate or storage failure cannot publish art.
    let finished = repo
        .finish_upload(actor, &digest, id, candidate.id, ready)
        .await;
    if let Err(failure) = finished {
        return error(failure);
    }
    if !ready {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    }
    let destination = match PgTranslationTeams::new(state.accounts.pool().clone())
        .current_slug(actor, id)
        .await
    {
        Ok(slug) => format!("/teams/{slug}"),
        Err(_) => format!("/me/teams/{id}"),
    };
    private_response(Redirect::to(&destination), &[])
}

pub(super) async fn public_image(
    State(state): State<CoverUploadState>,
    Path((id, kind)): Path<(i64, String)>,
) -> Response {
    let Some((kind, _)) = kind.strip_suffix(".webp").and_then(image_kind) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let repo = PgTeamMedia::new(state.accounts.pool().clone());
    let candidate = match repo.public_current(id).await {
        Ok(rows) => rows.into_iter().find(|row| row.kind == kind.as_str()),
        Err(failure) => return error(failure),
    };
    let Some(candidate) = candidate else {
        return deny(StatusCode::NOT_FOUND);
    };
    let image = match read_verified(state.storage.as_ref(), &candidate).await {
        Ok(image) => image,
        Err(status) => return deny(status),
    };
    // A moderation replacement or Team closure during S3 I/O denies delivery.
    match repo.public_current(id).await {
        Ok(rows) if rows.contains(&candidate) => image_response(image),
        Ok(_) => deny(StatusCode::NOT_FOUND),
        Err(failure) => error(failure),
    }
}

pub(super) async fn owner_preview(
    State(state): State<CoverUploadState>,
    Path((id, candidate_id)): Path<(i64, i64)>,
    headers: HeaderMap,
) -> Response {
    let (actor, digest) = match actor(&state, &headers).await {
        Ok(identity) => identity,
        Err(status) => return deny(status),
    };
    let repo = PgTeamMedia::new(state.accounts.pool().clone());
    let candidate = match repo.owner_current(actor, &digest, id).await {
        Ok(rows) => rows.into_iter().find(|row| {
            row.id == candidate_id && matches!(row.status.as_str(), "pending" | "approved")
        }),
        Err(failure) => return error(failure),
    };
    let Some(candidate) = candidate else {
        return deny(StatusCode::NOT_FOUND);
    };
    let image = match read_verified(state.storage.as_ref(), &candidate).await {
        Ok(image) => image,
        Err(status) => return deny(status),
    };
    match repo.owner_current(actor, &digest, id).await {
        Ok(rows) if rows.contains(&candidate) => image_response(image),
        Ok(_) => deny(StatusCode::NOT_FOUND),
        Err(failure) => error(failure),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_team_image_kinds_are_accepted() {
        assert!(image_kind("cover").is_some());
        assert!(image_kind("banner").is_some());
        assert!(image_kind("cover.webp").is_none());
        assert!(image_kind("../covers").is_none());
    }
}
