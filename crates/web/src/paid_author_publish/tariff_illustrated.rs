//! Explicit read-only B/G preflight for an illustrated tariff transition.
//! No HTTP route or tariff writer consumes this snapshot yet.
use sha2::{Digest, Sha256};
use std::time::Duration;
use tor_books::{
    repositories::paid_storage::{IllustratedTariffCandidate, PgPaidStorage},
    services::{authoring::AuthorError, paid_asset_markers::referenced_private_image_ids},
};
use tor_contracts::paid_delivery::{ChapterVersionRef, VerifiedChapterSourcePort};
use tor_storage::{
    repositories::paid_delivery::PgSelectedChapterSource, services::provider::PrivateObjectStore,
};
use zeroize::Zeroizing;

const PROOF_BUDGET: Duration = Duration::from_secs(60);

/// Resolve the owner-scoped snapshot, verify all selected physical bytes,
/// then resolve the entire snapshot again. No locks across network I/O.
pub async fn verify_illustrated_tariff_candidate<S: PrivateObjectStore>(
    books: &PgPaidStorage,
    source: &PgSelectedChapterSource<S>,
    actor: i64,
    book: i64,
    pinned: ChapterVersionRef,
) -> Result<IllustratedTariffCandidate, AuthorError> {
    tokio::time::timeout(PROOF_BUDGET, async {
        let initial = books
            .inspect_owned_illustrated_tariff_candidate(actor, book, pinned)
            .await?
            .ok_or(AuthorError::Conflict)?;
        verify_bytes(source, &initial).await?;
        let current = books
            .inspect_owned_illustrated_tariff_candidate(actor, book, pinned)
            .await?
            .ok_or(AuthorError::Conflict)?;
        if current != initial {
            return Err(AuthorError::Conflict);
        }
        Ok(initial)
    })
    .await
    .map_err(|_| AuthorError::Unavailable)?
}

async fn verify_bytes<S: PrivateObjectStore>(
    source: &PgSelectedChapterSource<S>,
    snapshot: &IllustratedTariffCandidate,
) -> Result<(), AuthorError> {
    let body = &snapshot.body;
    let markdown = Zeroizing::new(
        source
            .read_verified_chapter(body.pinned, body.encrypted(), &body.plaintext_sha256)
            .await
            .map_err(super::tariff_transition::map_delivery)?,
    );
    let digest: [u8; 32] = Sha256::digest(markdown.as_bytes()).into();
    if digest != body.plaintext_sha256
        || markdown.is_empty()
        || markdown.len() > 200_000
        || markdown.chars().count() > 50_000
        || markdown.contains('\0')
        || markdown.contains('\r')
    {
        return Err(AuthorError::Conflict);
    }
    let referenced =
        referenced_private_image_ids(&markdown).map_err(|_| AuthorError::Conflict)?;
    let mut attached: Vec<_> = snapshot
        .assets
        .iter()
        .map(|asset| asset.encrypted.object.object_id.as_str().to_owned())
        .collect();
    attached.sort_unstable();
    if attached != referenced {
        return Err(AuthorError::Conflict);
    }
    // Sequential reads bound transient plaintext memory to one image.
    for asset in &snapshot.assets {
        let image = source
            .read_verified_edition_asset(body.pinned, &body.object_id, &asset.encrypted)
            .await
            .map_err(super::tariff_transition::map_delivery)?;
        let bytes = Zeroizing::new(image.bytes);
        let digest: [u8; 32] = Sha256::digest(bytes.as_slice()).into();
        if image.media_type != asset.media_type || digest != asset.plaintext_sha256 {
            return Err(AuthorError::Conflict);
        }
    }
    Ok(())
}
