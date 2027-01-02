//! Cleanup of a server-derived import namespace, only after terminal state.
//! Never call this for a pending upload, a retry, an uncertain write or a stale
//! worker. Lifecycle expiry remains the recovery path if private S3 is down.
use super::ChapterImportObjectStore;
use crate::domain::{
    structured_source::{
        part_key, valid_legacy_root, SourceManifest, MAX_MANIFEST_BYTES, MAX_PARTS, SOURCE_FILENAME,
    },
    TerminalImportSource,
};
use std::time::Duration;

pub async fn cleanup_terminal_source(
    storage: &dyn ChapterImportObjectStore,
    source: &TerminalImportSource,
    verified_manifest: Option<&SourceManifest>,
) {
    // All admitted roots use exactly the owner/book/command namespace.
    // Never derive paths from data inside the manifest.
    let valid = if source.filename == SOURCE_FILENAME {
        part_key(&source.key, 0).is_some()
    } else {
        valid_legacy_root(&source.key)
    };
    if !valid {
        return;
    }
    let cleanup = async {
        if source.filename == SOURCE_FILENAME {
            let count = match verified_manifest {
                Some(manifest) => manifest.parts().len(),
                None => {
                    let loaded = match <[u8; 32]>::try_from(source.sha256.as_slice()) {
                        Ok(hash) => storage
                            .get_verified(&source.key, source.bytes, &hash, MAX_MANIFEST_BYTES)
                            .await
                            .ok()
                            .and_then(|bytes| SourceManifest::decode(&bytes).ok()),
                        Err(_) => None,
                    };
                    // A corrupt/missing root cannot identify a part count.
                    // The terminal command can never be reused, so only its
                    // bounded deterministic slots may be removed.
                    loaded.map_or(MAX_PARTS, |manifest| manifest.parts().len())
                }
            };
            for index in 0..count {
                if let Some(key) = part_key(&source.key, index) {
                    let _ = storage.delete(&key).await;
                }
            }
        }
        let _ = storage.delete(&source.key).await;
    };
    // A terminal database state does not become a failed request merely
    // because S3 cleanup is slow. Residue falls back to lifecycle expiry.
    let _ = tokio::time::timeout(Duration::from_secs(5), cleanup).await;
}
