use super::*;
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use tor_books::services::chapter_file_import::{
    fingerprint_for_mode,
    structured::{write_structured, MAX_STRUCTURED_BYTES},
    ChapterImportMode,
};
use tor_imports::domain::structured_source::{
    SourcePart, MAX_PARTS, MAX_PARTS_BYTES, SOURCE_FILENAME,
};

#[derive(Default)]
struct Store(HashMap<String, Vec<u8>>);

#[async_trait]
impl ChapterImportObjectStore for Store {
    async fn put_verified(
        &self,
        _key: &str,
        _bytes: &[u8],
        _hash: &[u8; 32],
    ) -> Result<(), ChapterImportStoreError> {
        panic!("source loading must not write")
    }

    async fn get_verified(
        &self,
        key: &str,
        expected_size: i64,
        sha256: &[u8; 32],
        max_bytes: usize,
    ) -> Result<Vec<u8>, ChapterImportStoreError> {
        let data = self
            .0
            .get(key)
            .ok_or(ChapterImportStoreError::Unavailable)?;
        let hash: [u8; 32] = Sha256::digest(data).into();
        if data.len() as i64 != expected_size || data.len() > max_bytes || &hash != sha256 {
            return Err(ChapterImportStoreError::Corrupt);
        }
        Ok(data.clone())
    }

    async fn delete(&self, _key: &str) -> Result<(), ChapterImportStoreError> {
        panic!("source loading must not delete")
    }
}

fn selected(count: i32) -> Vec<ImportedChapter> {
    (1..=count)
        .map(|number| ImportedChapter {
            number,
            title: format!("Chapter {number}"),
            body: "  Начало\nГлава 999: Ложная граница\nПродолжение\n".into(),
        })
        .collect()
}

fn fixture(parts: &[&[ImportedChapter]]) -> (ChapterImportClaim, Store, SourceManifest) {
    let key = "a".repeat(43);
    let source_key = format!("staging/chapters/7/42/{key}/selected");
    let mut store = Store::default();
    let mut descriptors = Vec::new();
    let chapters: Vec<_> = parts.iter().flat_map(|part| part.iter().cloned()).collect();
    for (index, part) in parts.iter().enumerate() {
        let mut bytes = Vec::new();
        write_structured(&mut bytes, part).unwrap();
        descriptors.push(SourcePart {
            bytes: bytes.len().try_into().unwrap(),
            chapters: part.len().try_into().unwrap(),
            sha256: Sha256::digest(&bytes).into(),
        });
        store.0.insert(part_key(&source_key, index).unwrap(), bytes);
    }
    let manifest = SourceManifest::new(descriptors).unwrap();
    let wire = manifest.encode();
    let claim = ChapterImportClaim {
        job_id: 1,
        parent_trace_id: None,
        actor_id: 7,
        book_id: 42,
        command_key: key,
        source_key,
        source_filename: SOURCE_FILENAME.into(),
        source_sha256: Sha256::digest(&wire).to_vec(),
        source_bytes: wire.len().try_into().unwrap(),
        approved_fingerprint: fingerprint_for_mode(ChapterImportMode::DraftBook, 42, &chapters)
            .to_vec(),
        expected_chapter_count: chapters.len().try_into().unwrap(),
        attempts: 1,
        epoch: 1,
    };
    (claim, store, manifest)
}

#[tokio::test]
async fn selected_parts_preserve_1501_exact_chapters_and_their_approved_order() {
    let source = selected(1501);
    let (claim, store, manifest) = fixture(&[&source[..501], &source[501..1000], &source[1000..]]);
    assert_eq!(read_parts(&store, &claim, &manifest).await.unwrap(), source);
    assert_eq!(MAX_PARTS_BYTES, MAX_STRUCTURED_BYTES + (MAX_PARTS - 1) * 12);
}

#[tokio::test]
async fn duplicate_numbers_across_parts_are_rejected_even_with_matching_fingerprint() {
    let first = selected(1);
    let mut second = first.clone();
    second[0].body = "different body".into();
    let (claim, store, manifest) = fixture(&[&first, &second]);
    assert_eq!(
        read_parts(&store, &claim, &manifest).await,
        Err(LoadError::Invalid("source_structure_invalid"))
    );
}

#[tokio::test]
async fn missing_corrupt_and_wrong_approval_are_distinguished() {
    let source = selected(2);
    let (mut claim, mut store, manifest) = fixture(&[&source[..1], &source[1..]]);
    let key = part_key(&claim.source_key, 1).unwrap();
    let original = store.0.remove(&key).unwrap();
    assert_eq!(
        read_parts(&store, &claim, &manifest).await,
        Err(LoadError::Unavailable("source_store_unavailable"))
    );
    let mut corrupt = original.clone();
    corrupt[12] ^= 1;
    store.0.insert(key.clone(), corrupt);
    assert_eq!(
        read_parts(&store, &claim, &manifest).await,
        Err(LoadError::Invalid("source_object_invalid"))
    );
    store.0.insert(key, original);
    claim.approved_fingerprint[0] ^= 1;
    assert_eq!(
        read_parts(&store, &claim, &manifest).await,
        Err(LoadError::Invalid("preview_changed"))
    );
    claim.expected_chapter_count = 1;
    assert_eq!(
        read_parts(&store, &claim, &manifest).await,
        Err(LoadError::Invalid("preview_changed"))
    );
}
