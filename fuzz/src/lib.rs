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
    archive_with_method(entries, zip::CompressionMethod::Stored)
}

pub fn archive_with_method(entries: &[(&str, &[u8])], method: zip::CompressionMethod) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(method);
    for (name, data) in entries {
        writer.start_file(*name, options).expect("fixed synthetic member");
        writer.write_all(data).expect("in-memory write");
    }
    writer.finish().expect("synthetic archive").into_inner()
}


/// Plain nonempty ASCII fixture content, derived from a bounded mutation.
pub fn synthetic_body(data: &[u8]) -> String {
    let mut body = String::from("Body ");
    body.extend(data.iter().take(128).map(|byte| char::from(b'a' + byte % 26)));
    body.push('z');
    body
}

/// Only call with synthetic_body output or other plain ASCII fixture text.
pub fn word_xml(body: &str) -> String {
    format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{body} &amp;</w:t><w:tab/><w:t>line</w:t><w:br/><w:t>end</w:t></w:r></w:p></w:body></w:document>"#)
}

pub mod account_validation;
pub mod entitlement;
pub mod finance_commands;
pub mod finance_allocation;
mod finance_model;
pub mod media_decode;

#[cfg(test)]
mod quality_contracts;
#[cfg(test)]
mod quality_import;
#[cfg(test)]
mod quality_storage;

pub mod reading_progress;

pub mod recommendation_feedback;

pub mod search_filters;

pub mod editorial_commands;

pub mod mail_feedback;
