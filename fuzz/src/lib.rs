//! Synthetic in-memory import helpers; never write a member to a filesystem.
use std::{collections::HashSet, io::{Cursor, Write}};
use tor_books::services::chapter_file_import::{
    ChapterImportMode, ImportedChapter, MAX_CHAPTER_CHARS, MAX_IMPORT_CHAPTERS,
    fingerprint_for_mode, is_append_after, mode_for_fingerprint,
};

pub fn check_chapters(chapters: &[ImportedChapter]) {
    assert!(!chapters.is_empty());
    assert!(chapters.len() <= MAX_IMPORT_CHAPTERS);
    let mut ids = HashSet::new();
    for chapter in chapters {
        assert!((1..=1_000_000).contains(&chapter.number));
        assert!(ids.insert(chapter.number));
        assert!(!chapter.title.trim().is_empty());
        assert!(chapter.title.chars().count() <= 200);
        assert!(!chapter.body.trim().is_empty());
        assert!(chapter.body.chars().count() <= MAX_CHAPTER_CHARS);
        assert!(!chapter.body.contains(['\0', '\u{fffd}', '\r']));
    }
    let ordered = chapters.windows(2).all(|pair| pair[0].number < pair[1].number);
    assert_eq!(is_append_after(0, chapters), ordered);
    assert!(!is_append_after(chapters[0].number, chapters));
    let draft = fingerprint_for_mode(ChapterImportMode::DraftBook, 1, chapters);
    let append = fingerprint_for_mode(ChapterImportMode::PublishedAppend, 1, chapters);
    assert_ne!(draft, append);
    assert_ne!(draft, fingerprint_for_mode(ChapterImportMode::DraftBook, 2, chapters));
    assert_eq!(mode_for_fingerprint(1, chapters, &draft), Some(ChapterImportMode::DraftBook));
    assert_eq!(mode_for_fingerprint(1, chapters, &append), Some(ChapterImportMode::PublishedAppend));
    assert_eq!(mode_for_fingerprint(2, chapters, &draft), None);
}

/// Rebuild a small stored ZIP so the mutated inner content has valid CRC and offsets.
pub fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        writer.start_file(*name, options).expect("fixed synthetic member");
        writer.write_all(data).expect("in-memory write");
    }
    writer.finish().expect("synthetic archive").into_inner()
}
