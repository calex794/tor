//! Original DROP-03/DROP-06 bridge: private, C-reauthorized Range preflight.
//! This function is intentionally not attached to any HTTP route or S349
//! grant. There are no client-selected ranges or full PACK presigned URLs.
use tor_books::repositories::free_pack_attach::PgFreePackCatalog;
use tor_reading::repositories::free_s3_ref::{CurrentFreeStorageRef, FreeS3Ref, PgFreeS3Ref};
use tor_storage::{
    domain::provider::StorageError,
    services::{
        free_chapter::FreeChapterObject,
        free_pack_read::{
            read_reauthorized_pack, read_reauthorized_pack_with_identity, PackFrameStore,
        },
        free_placement::{
            plan_after_acl, FreePhysicalPlacement, FreeReadPlan, PackMetadata,
            ValidatedPackReference,
        },
    },
};

#[derive(Clone, Copy)]
pub enum FreePackReadMode {
    Published,
    Saved { version_id: i64 },
}
/// C performs the same live checks as the current S349 SINGLE grant, both
/// before and after S3 Range. B returns only a succeeded, fully verified
/// candidate whose edition hash, size and bucket exactly match C's result.
/// G downloads and decompresses only one verified frame; neither a neighbor
/// nor a whole-pack capability is exposed to the caller.
///
/// Only internal callers may invoke this until the original plan's DROP-06
/// HTTP gateway and separate feature-gated CAS cutover have been accepted.
pub async fn read_authorized_candidate<Store: PackFrameStore>(
    c: &PgFreeS3Ref,
    b: &PgFreePackCatalog,
    s3: &Store,
    chapter: i64,
    session_digest: Option<&[u8; 32]>,
    mode: FreePackReadMode,
) -> Result<Vec<u8>, StorageError> {
    if chapter <= 0 || matches!(mode, FreePackReadMode::Saved { version_id } if version_id <= 0) {
        return Err(StorageError::Invalid);
    }
    let resolve = || async move {
        let result = match mode {
            FreePackReadMode::Published => c.for_session(chapter, session_digest).await,
            FreePackReadMode::Saved { version_id } => {
                c.for_saved_session(chapter, version_id, session_digest)
                    .await
            }
        };
        let authorized: FreeS3Ref = match result.map_err(|_| StorageError::Unavailable)? {
            Some(record) => record,
            None => return Ok(None),
        };
        let candidate = b
            .verified_free_range_candidate(
                authorized.chapter_id,
                authorized.version_id,
                authorized.sha256,
                authorized.size_bytes,
                &authorized.bucket,
            )
            .await
            .map_err(|_| StorageError::Unavailable)?;
        let Some(candidate) = candidate else {
            return Ok(None);
        };
        let edition = FreeChapterObject::from_metadata(
            authorized.chapter_id,
            authorized.version_id,
            authorized.sha256,
            authorized.size_bytes,
        )?;
        let metadata = PackMetadata {
            bucket: candidate.bucket,
            key: candidate.key,
            pack_bytes: candidate.pack_bytes,
            seek_table_start: candidate.seek_table_start,
            frame_offset: candidate.frame_offset,
            frame_bytes: candidate.frame_bytes,
            pack_sha256: candidate.pack_sha256,
            manifest_sha256: candidate.manifest_sha256,
        };
        let reference = ValidatedPackReference::new(edition.clone(), metadata)?;
        let plan: FreeReadPlan = plan_after_acl(&edition, FreePhysicalPlacement::Pack(reference))?;
        Ok(Some(plan))
    };
    read_reauthorized_pack(resolve, s3).await
}

/// Current authority includes policy revision and exact active generation.
/// Historic pinned editions retain their independently authenticated contract.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ActivePackAuthority {
    Current(CurrentFreeStorageRef),
    Saved(FreeS3Ref),
}

impl ActivePackAuthority {
    pub(crate) fn edition(&self) -> &FreeS3Ref {
        match self {
            Self::Current(current) => &current.edition,
            Self::Saved(saved) => saved,
        }
    }

    pub(crate) fn requires_same_origin(&self) -> bool {
        matches!(self, Self::Current(current) if current.requires_same_origin)
    }
}

async fn active_authority(
    c: &PgFreeS3Ref,
    chapter: i64,
    session_digest: Option<&[u8; 32]>,
    mode: FreePackReadMode,
) -> Result<Option<ActivePackAuthority>, StorageError> {
    let result = match mode {
        FreePackReadMode::Published => c
            .current_pack_session(chapter, session_digest)
            .await
            .map(|record| record.map(ActivePackAuthority::Current)),
        FreePackReadMode::Saved { version_id } => c
            .for_saved_active_pack_session(chapter, version_id, session_digest)
            .await
            .map(|record| record.map(ActivePackAuthority::Saved)),
    };
    result.map_err(|_| StorageError::Unavailable)
}

/// Resolve the C authority, B's exact proven active frame and C again.
/// A missing C authority can mean SINGLE, but missing B proof after a
/// positive PACK authority is an error, never a fallback to SINGLE.
pub(crate) async fn resolve_active_pack(
    c: &PgFreeS3Ref,
    b: &PgFreePackCatalog,
    chapter: i64,
    session_digest: Option<&[u8; 32]>,
    mode: FreePackReadMode,
) -> Result<Option<(ActivePackAuthority, FreeReadPlan)>, StorageError> {
    if chapter <= 0 || matches!(mode, FreePackReadMode::Saved { version_id } if version_id <= 0) {
        return Err(StorageError::Invalid);
    }
    let Some(authority) = active_authority(c, chapter, session_digest, mode).await? else {
        return Ok(None);
    };
    let source = authority.edition();
    let candidate = match &authority {
        ActivePackAuthority::Current(current) => {
            b.active_verified_free_range_at_generation(
                source.chapter_id,
                source.version_id,
                source.sha256,
                source.size_bytes,
                &source.bucket,
                current.generation.ok_or(StorageError::Conflict)?,
            )
            .await
        }
        ActivePackAuthority::Saved(_) => {
            b.active_verified_free_range(
                source.chapter_id,
                source.version_id,
                source.sha256,
                source.size_bytes,
                &source.bucket,
            )
            .await
        }
    }
    .map_err(|_| StorageError::Unavailable)?
    .ok_or(StorageError::Unavailable)?;
    let edition = FreeChapterObject::from_metadata(
        source.chapter_id,
        source.version_id,
        source.sha256,
        source.size_bytes,
    )?;
    let reference = ValidatedPackReference::new(
        edition.clone(),
        PackMetadata {
            bucket: candidate.bucket,
            key: candidate.key,
            pack_bytes: candidate.pack_bytes,
            seek_table_start: candidate.seek_table_start,
            frame_offset: candidate.frame_offset,
            frame_bytes: candidate.frame_bytes,
            pack_sha256: candidate.pack_sha256,
            manifest_sha256: candidate.manifest_sha256,
        },
    )?;
    let plan = plan_after_acl(&edition, FreePhysicalPlacement::Pack(reference))?;
    match active_authority(c, chapter, session_digest, mode).await? {
        None => Err(StorageError::Invalid),
        Some(fresh) if fresh != authority => Err(StorageError::Conflict),
        Some(_) => Ok(Some((authority, plan))),
    }
}

/// C and B resolve before and after the private Range GET, all within
/// the existing G deadline. Even an unchanged frame is not released if
/// the policy revision, session eligibility or active generation changed.
pub async fn read_authorized_active<Store: PackFrameStore>(
    c: &PgFreeS3Ref,
    b: &PgFreePackCatalog,
    s3: &Store,
    chapter: i64,
    session_digest: Option<&[u8; 32]>,
    mode: FreePackReadMode,
) -> Result<(FreeS3Ref, Vec<u8>), StorageError> {
    let (authority, bytes) =
        read_authorized_active_identity(c, b, s3, chapter, session_digest, mode).await?;
    Ok((authority.edition().clone(), bytes))
}

/// HTTP retains the exact authorization kind through delivery accounting.
pub(crate) async fn read_authorized_active_identity<Store: PackFrameStore>(
    c: &PgFreeS3Ref,
    b: &PgFreePackCatalog,
    s3: &Store,
    chapter: i64,
    session_digest: Option<&[u8; 32]>,
    mode: FreePackReadMode,
) -> Result<(ActivePackAuthority, Vec<u8>), StorageError> {
    read_reauthorized_pack_with_identity(
        || resolve_active_pack(c, b, chapter, session_digest, mode),
        s3,
    )
    .await
}
