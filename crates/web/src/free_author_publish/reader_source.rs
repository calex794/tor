//! Full-source validation for authenticated chapter comments and text issues.
//! No URLs or source bytes leave the trusted service through this port.
use super::{map_storage, PgFreeAuthorPublisher};
use crate::free_pack_gateway::{resolve_active_pack, FreePackReadMode};
use tor_books::{
    repositories::free_pack_attach::PgFreePackCatalog,
    services::authoring::AuthorError,
};
use tor_storage::services::{
    free_chapter::{FreeChapterObject, FreeChapterStore},
    free_pack_read::PackReadDeadline,
};

impl<S: FreeChapterStore> PgFreeAuthorPublisher<S> {
    pub(super) async fn reader_source(
        &self,
        chapter: i64,
        version: i64,
        digest: Option<&[u8; 32]>,
    ) -> Result<Option<String>, AuthorError> {
        if chapter <= 0 || version <= 0 {
            return Ok(None);
        }
        let deadline = PackReadDeadline::start();
        let placement = PgFreePackCatalog::new(self.repository.pool().clone());
        let pack = || {
            resolve_active_pack(
                &self.references,
                &placement,
                chapter,
                digest,
                FreePackReadMode::Published,
            )
        };
        // Resolve current active PACK first. A proof failure is not SINGLE.
        if let Some(before) = deadline
            .wait(pack())
            .await
            .map_err(map_storage)?
            .map_err(map_storage)?
        {
            let edition = before.0.edition();
            if edition.version_id != version {
                return Ok(None);
            }
            if edition.bucket != self.bucket {
                return Err(AuthorError::Unavailable);
            }
            let frame = before.1.pack_frame().ok_or(AuthorError::Unavailable)?;
            let bytes = deadline
                .wait(self.store.get_verified_pack(frame))
                .await
                .map_err(map_storage)?
                .map_err(map_storage)?;
            let after = deadline
                .wait(pack())
                .await
                .map_err(map_storage)?
                .map_err(map_storage)?;
            if after.as_ref() != Some(&before) {
                return Err(AuthorError::Missing);
            }
            return String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| AuthorError::Unavailable);
        }
        // Restricted SINGLE is valid here because no transferable grant
        // is issued; only the trusted validator receives the source.
        let single = || self.references.current_single_session(chapter, digest);
        let before = deadline
            .wait(single())
            .await
            .map_err(map_storage)?
            .map_err(|_| AuthorError::Unavailable)?;
        let Some(before) = before.filter(|r| r.edition.version_id == version) else {
            return Ok(None);
        };
        let edition = &before.edition;
        if edition.bucket != self.bucket {
            return Err(AuthorError::Unavailable);
        }
        let object =
            FreeChapterObject::from_metadata(chapter, version, edition.sha256, edition.size_bytes)
                .map_err(map_storage)?;
        let bytes = deadline
            .wait(self.store.get_verified(&object))
            .await
            .map_err(map_storage)?
            .map_err(map_storage)?;
        if !deadline
            .wait(self.references.record_single_delivery(edition))
            .await
            .map_err(map_storage)?
            .map_err(|_| AuthorError::Unavailable)?
        {
            return Err(AuthorError::Unavailable);
        }
        let after = deadline
            .wait(single())
            .await
            .map_err(map_storage)?
            .map_err(|_| AuthorError::Unavailable)?;
        if after.as_ref() != Some(&before) {
            return Err(AuthorError::Missing);
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| AuthorError::Unavailable)
    }
}
