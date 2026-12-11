//! Raw DOCX mutation and XML parsing reached through a valid synthetic ZIP.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_books::services::{chapter_file_import::MAX_IMPORT_BYTES, docx_import::extract_docx_text};
use tor_fuzz::archive;

fn check(source: &[u8]) {
    let extracted = extract_docx_text(source);
    assert_eq!(extracted, extract_docx_text(source));
    if let Ok(text) = extracted {
        assert!(!text.trim().is_empty());
        assert!(text.len() <= MAX_IMPORT_BYTES);
    }
}

fuzz_target!(|data: &[u8]| {
    check(data);
    let source = archive(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", data),
    ]);
    check(&source);
    let unsafe_member = archive(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", data),
        ("../escape.txt", b"synthetic"),
    ]);
    assert!(extract_docx_text(&unsafe_member).is_err());
});
