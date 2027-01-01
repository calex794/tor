//! S023: load legacy sources and immutable selected-chapter manifests.
//! Storage verification is followed by independent structural validation,
//! whole-batch count/uniqueness checks and the original approval fingerprint.
use tor_books::services::chapter_file_import::{
    mode_for_fingerprint, parse_text,
    structured::{encoded_len, read_structured},
    ImportedChapter,
};
use tor_imports::{
    domain::{
        structured_source::{part_key, SourceManifest, MAX_PART_BYTES},
        ChapterImportClaim,
    },
    services::{ChapterImportObjectStore, ChapterImportStoreError},
};

#[derive(Debug, Eq, PartialEq)]
pub(super) enum LoadError {
    Invalid(&'static str),
    Unavailable(&'static str),
}

fn approved(
    book: i64,
    count: i32,
    fingerprint: &[u8],
    chapters: &[ImportedChapter],
) -> Result<(), LoadError> {
    if usize::try_from(count).ok() != Some(chapters.len())
        || mode_for_fingerprint(book, chapters, fingerprint).is_none()
    {
        return Err(LoadError::Invalid("preview_changed"));
    }
    Ok(())
}

pub(super) async fn read_legacy(
    claim: &ChapterImportClaim,
    bytes: Vec<u8>,
) -> Result<Vec<ImportedChapter>, LoadError> {
    let filename = claim.source_filename.clone();
    let expected_count = claim.expected_chapter_count;
    let fingerprint = claim.approved_fingerprint.clone();
    let book = claim.book_id;
    tokio::task::spawn_blocking(move || {
        let text =
            String::from_utf8(bytes).map_err(|_| LoadError::Invalid("source_encoding_invalid"))?;
        let chapters = parse_text(&filename, &text)
            .map_err(|_| LoadError::Invalid("source_structure_invalid"))?;
        approved(book, expected_count, &fingerprint, &chapters)?;
        Ok(chapters)
    })
    .await
    .map_err(|_| LoadError::Unavailable("source_parse_unavailable"))?
}

pub(super) async fn read_parts(
    storage: &dyn ChapterImportObjectStore,
    claim: &ChapterImportClaim,
    manifest: &SourceManifest,
) -> Result<Vec<ImportedChapter>, LoadError> {
    if u32::try_from(claim.expected_chapter_count).ok() != Some(manifest.chapters()) {
        return Err(LoadError::Invalid("preview_changed"));
    }
    let mut chapters = Vec::new();
    for (index, part) in manifest.parts().iter().enumerate() {
        let key = part_key(&claim.source_key, index)
            .ok_or(LoadError::Invalid("source_manifest_invalid"))?;
        let bytes = storage
            .get_verified(
                &key,
                i64::from(part.bytes),
                &part.sha256,
                MAX_PART_BYTES,
            )
            .await
            .map_err(|error| match error {
                ChapterImportStoreError::Unavailable => {
                    LoadError::Unavailable("source_store_unavailable")
                }
                _ => LoadError::Invalid("source_object_invalid"),
            })?;
        let expected = part.chapters;
        let decoded = tokio::task::spawn_blocking(move || {
            let decoded = read_structured(bytes.as_slice())
                .map_err(|_| LoadError::Invalid("source_structure_invalid"))?;
            if u32::try_from(decoded.len()).ok() != Some(expected) {
                return Err(LoadError::Invalid("source_manifest_invalid"));
            }
            Ok(decoded)
        })
        .await
        .map_err(|_| LoadError::Unavailable("source_parse_unavailable"))??;
        chapters.extend(decoded);
    }
    let count = claim.expected_chapter_count;
    let fingerprint = claim.approved_fingerprint.clone();
    let book = claim.book_id;
    tokio::task::spawn_blocking(move || {
        // Per-part validation is not enough: a duplicate can appear across
        // parts, and the total canonical byte budget applies to the whole job.
        encoded_len(&chapters).map_err(|_| LoadError::Invalid("source_structure_invalid"))?;
        approved(book, count, &fingerprint, &chapters)?;
        Ok(chapters)
    })
    .await
    .map_err(|_| LoadError::Unavailable("source_parse_unavailable"))?
}

#[cfg(test)]
mod tests;
