//! Raw DOCX mutation and XML parsing reached through a valid synthetic ZIP.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_books::services::{chapter_file_import::MAX_IMPORT_BYTES, docx_import::extract_docx_text};
use tor_fuzz::{archive, synthetic_body, word_xml};

fn check(source: &[u8]) {
    let extracted = extract_docx_text(source);
    assert_eq!(extracted, extract_docx_text(source));
    if let Ok(text) = extracted {
        assert!(!text.trim().is_empty());
        assert!(text.len() <= MAX_IMPORT_BYTES);
    }
}

fn check_entry_count(spec: &[u8]) {
    let count = 255 + usize::from(spec.first().copied().unwrap_or_default() % 3);
    let body = synthetic_body(spec);
    let xml = word_xml(&body);
    let names: Vec<_> = (0..count - 2).map(|n| format!("word/extra{n}.xml")).collect();
    let mut members = vec![("[Content_Types].xml", b"<Types/>".as_slice()),
                           ("word/document.xml", xml.as_bytes())];
    members.extend(names.iter().map(|name| (name.as_str(), b"".as_slice())));
    let result = extract_docx_text(&archive(&members));
    if count <= 256 {
        assert_eq!(result.unwrap(), format!("{body} &\tline\nend\n"));
    } else {
        assert!(result.is_err());
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(spec) = data.strip_prefix(b"FZD:") {
        check_entry_count(spec);
        return;
    }
    check(data);
    let body = synthetic_body(data);
    let xml = word_xml(&body);
    let valid = archive(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", xml.as_bytes()),
    ]);
    assert_eq!(extract_docx_text(&valid).unwrap(), format!("{body} &\tline\nend\n"));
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
