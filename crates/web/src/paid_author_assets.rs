//! S065/B/G: owner-only private image preparation for an immutable paid draft.
//! No public route or media URL is exposed here. Publication remains B-owned.
use std::sync::Arc;
use tor_books::{
    repositories::{paid_assets::PgPaidAssets, paid_storage::PgPaidStorage, PgCatalog},
    services::authoring::{AuthorError, SaveChapter},
};
use tor_contracts::paid_delivery::{ChapterVersionRef, ObjectId, PositiveId};
use tor_storage::{
    domain::provider::valid_private_bucket,
    repositories::registry::PgStorageRegistry,
    services::{
        crypto::{fresh_private_object_id, seal_asset_with_keyring, ContentKeyring, CryptoError},
        provider::{upload_and_verify, PrivateObjectStore},
    },
};

pub struct PgPaidAuthorAssets<S> {
    paid: PgPaidStorage,
    assets: PgPaidAssets,
    registry: PgStorageRegistry,
    store: S,
    keyring: Arc<ContentKeyring>,
    bucket: String,
}

impl<S: PrivateObjectStore> PgPaidAuthorAssets<S> {
    pub fn new(
        catalog: PgCatalog,
        store: S,
        keyring: Arc<ContentKeyring>,
        bucket: String,
    ) -> Result<Self, &'static str> {
        if !valid_private_bucket(&bucket) {
            return Err("Invalid private author media bucket");
        }
        let pool = catalog.into_pool();
        Ok(Self {
            paid: PgPaidStorage::new(pool.clone()),
            assets: PgPaidAssets::new(pool.clone()),
            registry: PgStorageRegistry::new(pool),
            store,
            keyring,
            bucket,
        })
    }

    /// First reserve B's unpublished paid version from the SAME immutable
    /// SaveChapter command that will be published. An unknown/foreign author
    /// is rejected before any private S3 upload. This library path is NOT a
    /// browser endpoint; a future author form must provide a stable mapping
    /// between its placeholders and the returned server-minted object ID.
    pub async fn upload_to_draft(
        &self,
        actor: i64,
        request: &SaveChapter,
        ordinal: i16,
        bytes: &[u8],
        mime: &str,
    ) -> Result<ObjectId, AuthorError> {
        if !(1..=64).contains(&ordinal)
            || !matches!(mime, "image/png" | "image/jpeg" | "image/webp")
            || bytes.is_empty()
            || bytes.len() > 8 * 1024 * 1024
        {
            return Err(AuthorError::Invalid);
        }
        // A retry of the library-only upload must preserve the original
        // server-issued UUID. Never mint another ID for identical attached
        // bytes, but still fence owner, command payload and publication.
        let pending = self.paid.prepare_new_paid_chapter(actor, request).await?;
        if pending.published {
            return Err(AuthorError::Conflict);
        }
        let pinned = ChapterVersionRef {
            chapter_id: PositiveId::new(pending.chapter_id)
                .map_err(|_| AuthorError::Unavailable)?,
            version_id: PositiveId::new(pending.version_id)
                .map_err(|_| AuthorError::Unavailable)?,
        };
        let digest = tor_storage::services::crypto::sha256_bytes(bytes);
        if let Some(existing) = self
            .assets
            .existing_draft_upload(actor, pinned, ordinal, mime, &digest)
            .await?
        {
            return Ok(existing);
        }
        let object_id = fresh_private_object_id().map_err(|_| AuthorError::Unavailable)?;
        self.upload_to_draft_with_id(actor, request, ordinal, bytes, mime, &object_id)
            .await
    }

    /// The HTTP illustrated form derives this UUID from a fresh high-entropy
    /// command key *before* B freezes the Markdown. Client input never selects
    /// the UUID; replays keep both the marker and the same image identity.
    pub(crate) async fn upload_to_draft_with_id(
        &self,
        actor: i64,
        request: &SaveChapter,
        ordinal: i16,
        bytes: &[u8],
        mime: &str,
        object_id: &ObjectId,
    ) -> Result<ObjectId, AuthorError> {
        self.upload_to_draft_with_id_mode(actor, request, ordinal, bytes, (mime, object_id), false)
            .await
    }

    /// FND-00: reserve the illustration against a bodyless paid V1, never
    /// writing the Markdown into PostgreSQL. No HTTP caller is switched here.
    pub async fn upload_to_draft_with_id_bodyless(
        &self,
        actor: i64,
        request: &SaveChapter,
        ordinal: i16,
        bytes: &[u8],
        mime: &str,
        object_id: &ObjectId,
    ) -> Result<ObjectId, AuthorError> {
        self.upload_to_draft_with_id_mode(actor, request, ordinal, bytes, (mime, object_id), true)
            .await
    }

    async fn upload_to_draft_with_id_mode(
        &self,
        actor: i64,
        request: &SaveChapter,
        ordinal: i16,
        bytes: &[u8],
        image: (&str, &ObjectId),
        bodyless: bool,
    ) -> Result<ObjectId, AuthorError> {
        let (mime, object_id) = image;
        if !(1..=64).contains(&ordinal) {
            return Err(AuthorError::Invalid);
        }
        let media_type = match mime {
            "image/png" => "image/png",
            "image/jpeg" => "image/jpeg",
            "image/webp" => "image/webp",
            _ => return Err(AuthorError::Invalid),
        };
        // G rejects invalid magic, zero-sized objects, excessive byte counts
        // and unsupported types before S3. H separately validates dimensions.
        if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
            return Err(AuthorError::Invalid);
        }
        let pending = if bodyless {
            self.paid
                .prepare_new_paid_chapter_bodyless(actor, request)
                .await?
        } else {
            self.paid.prepare_new_paid_chapter(actor, request).await?
        };
        if pending.published {
            return Err(AuthorError::Conflict);
        }
        let pinned = ChapterVersionRef {
            chapter_id: PositiveId::new(pending.chapter_id)
                .map_err(|_| AuthorError::Unavailable)?,
            version_id: PositiveId::new(pending.version_id)
                .map_err(|_| AuthorError::Unavailable)?,
        };
        // The server, not the browser, mints the private object ID. Its
        // canonical chapter/version/hash AAD is immutable after G sealing.
        let digest = tor_storage::services::crypto::sha256_bytes(bytes);
        if let Some(existing) = self
            .assets
            .existing_draft_upload(actor, pinned, ordinal, media_type, &digest)
            .await?
        {
            return if existing == *object_id {
                Ok(existing)
            } else {
                Err(AuthorError::Conflict)
            };
        }
        // Image encryption can consume up to 8 MiB per job. Keep its CPU
        // cost off the HTTP executor and zeroize the private copy on drop.
        let image = zeroize::Zeroizing::new(bytes.to_vec());
        let object_for_seal = object_id.clone();
        let keyring = Arc::clone(&self.keyring);
        let sealed = crate::cpu_work::run(move || {
            seal_asset_with_keyring(pinned, object_for_seal, &image, media_type, &keyring)
        })
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .map_err(|error| match error {
            CryptoError::InvalidMaterial => AuthorError::Invalid,
            _ => AuthorError::Unavailable,
        })?;
        let object = self
            .registry
            .reserve_pending_asset(&sealed, &self.keyring, &self.bucket)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        // PUT alone is not a trusted image: verify actual S3 GET and digest
        // before G-ready, then let B atomically bind it to the exact draft.
        let receipt = upload_and_verify(&self.store, &object, &sealed.ciphertext)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        self.registry
            .mark_ready(&receipt)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        match self
            .assets
            .attach_prepared(actor, pinned, ordinal, media_type, object_id)
            .await
        {
            Ok(()) => Ok(object_id.clone()),
            Err(AuthorError::Conflict) => self
                .assets
                .existing_draft_upload(actor, pinned, ordinal, media_type, &digest)
                .await?
                .filter(|existing| existing == object_id)
                .ok_or(AuthorError::Conflict),
            Err(error) => Err(error),
        }
    }
}
