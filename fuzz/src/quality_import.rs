//! Exact parser controls with synthetic in-memory containers.
use super::{archive, word_xml};
use tor_books::services::{
    chapter_file_import::{ImportError, parse_text, valid_filename},
    docx_import::extract_docx_text,
    zip_import::extract_zip_text,
};

#[test]
fn text_exact_limits() {
    for count in [49_999, 50_000, 50_001] {
        let text = format!("Глава 1: A\n{}", "x".repeat(count));
        assert_eq!(parse_text("test.txt", &text).is_ok(), count <= 50_000);
    }
    for count in [499, 500, 501, 1001] {
        let source: String = (1..=count).map(|n| format!("Глава {n}: A\nbody\n")).collect();
        assert_eq!(parse_text("test.txt", &source).unwrap().len(), count);
    }
    let mut text = String::from("Глава 1: A\nbody\n");
    text.push_str(&" ".repeat(700_000 - text.len()));
    assert_eq!(parse_text("test.txt", &text).unwrap()[0].body, "body");
    text.push(' ');
    assert_eq!(parse_text("test.txt", &text), Err(ImportError::TooLarge));
    assert!(valid_filename(&format!("{}.txt", "a".repeat(124))));
    assert!(!valid_filename(&format!("{}.txt", "a".repeat(125))));
}

#[test]
fn zip_exact_member_count_and_rejection() {
    for count in [100, 101] {
        let owned: Vec<_> = (1..=count).rev().map(|n| (
            format!("chapter{n}.txt"), format!("Глава {n}: A\nbody")
        )).collect();
        let members: Vec<_> = owned.iter().map(|(name, body)| (name.as_str(), body.as_bytes())).collect();
        let bytes = archive(&members);
        let result = extract_zip_text(&bytes, "utf-8");
        assert_eq!(result.is_ok(), count == 100);
        if let Ok(text) = result {
            let chapters = parse_text("test.txt", &text).unwrap();
            assert_eq!(chapters.len(), count);
            assert_eq!(chapters[0].number, 1);
            assert_eq!(chapters[count - 1].number, 100);
        }
    }
    let body = "Глава 1: A\nbody".as_bytes();
    assert!(extract_zip_text(&archive(&[("chapter1.txt", body), ("CHAPTER1.TXT", body)]), "utf-8").is_err());
    assert_eq!(extract_zip_text(&vec![0; 1_250_001], "utf-8"), Err(ImportError::TooLarge));
}

#[test]
fn docx_exact_output_dtd_and_entry_count() {
    let xml = word_xml("Body");
    let valid = archive(&[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", xml.as_bytes())]);
    assert_eq!(extract_docx_text(&valid).unwrap(), "Body &\tline\nend\n");
    let dtd = format!("<!DOCTYPE w:document [<!ENTITY x \"synthetic\">]>{xml}");
    assert!(extract_docx_text(&archive(&[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", dtd.as_bytes())])).is_err());
    assert!(extract_docx_text(&archive(&[("word/document.xml", xml.as_bytes())])).is_err());
    for count in [256, 257] {
        let names: Vec<_> = (0..count - 2).map(|n| format!("word/extra{n}.xml")).collect();
        let mut members = vec![("[Content_Types].xml", b"<Types/>".as_slice()), ("word/document.xml", xml.as_bytes())];
        members.extend(names.iter().map(|name| (name.as_str(), b"".as_slice())));
        let result = extract_docx_text(&archive(&members));
        assert_eq!(result.is_ok(), count == 256);
    }
    assert_eq!(extract_docx_text(&vec![0; 1_250_001]), Err(ImportError::TooLarge));
}
