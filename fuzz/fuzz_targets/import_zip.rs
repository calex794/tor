//! Raw container mutation plus valid CRC/offsets around mutated chapter content.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_books::services::{
    chapter_file_import::{parse_text, MAX_IMPORT_BYTES},
    zip_import::extract_zip_text,
};
use tor_fuzz::{archive, archive_with_method, check_chapters, synthetic_body};

fn check(source: &[u8], encoding: &str) {
    let decoded = extract_zip_text(source, encoding);
    assert_eq!(decoded, extract_zip_text(source, encoding));
    if let Ok(text) = decoded {
        assert!(text.len() <= MAX_IMPORT_BYTES);
        check_chapters(&parse_text("assembled.txt", &text).expect("accepted complete chapters"));
    }
}

fn check_member_count(spec: &[u8]) {
    let count = 99 + usize::from(spec.first().copied().unwrap_or_default() % 3);
    let owned: Vec<_> = (1..=count).rev().map(|n| (
        format!("chapter{n}.txt"), format!("Глава {n}: A\nbody")
    )).collect();
    let entries: Vec<_> = owned.iter().map(|(name, body)| (name.as_str(), body.as_bytes())).collect();
    let source = archive(&entries);
    let result = extract_zip_text(&source, "utf-8");
    if count <= 100 {
        let text = result.unwrap();
        let expected: String = (1..=count).map(|n| format!("Глава {n}: A\nbody\n")).collect();
        assert_eq!(text, expected);
    } else {
        assert!(result.is_err());
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(spec) = data.strip_prefix(b"FZZ:") {
        check_member_count(spec);
        return;
    }
    check(data, "utf-8");
    check(data, "windows-1251");
    assert!(extract_zip_text(data, "unsupported-encoding").is_err());
    let body_text = synthetic_body(data);
    let one = format!("Глава 1: First\n{body_text}");
    let two = "Глава 2: Second\nSecond body";
    let ten = "Глава 10: Last\nLast body";
    let method = if data.first().copied().unwrap_or_default() % 2 == 0 {
        zip::CompressionMethod::Stored
    } else {
        zip::CompressionMethod::Deflated
    };
    let ordered = archive_with_method(&[
        ("chapter10.txt", ten.as_bytes()),
        ("chapter2.txt", two.as_bytes()),
        ("chapter1.txt", one.as_bytes()),
    ], method);
    let extracted = extract_zip_text(&ordered, "utf-8").unwrap();
    let chapters = parse_text("assembled.txt", &extracted).unwrap();
    assert_eq!(chapters.iter().map(|chapter| chapter.number).collect::<Vec<_>>(), [1, 2, 10]);
    assert_eq!(chapters[0].body, body_text);
    assert_eq!(chapters[1].body, "Second body");
    assert_eq!(chapters[2].body, "Last body");
    let Some((&selector, body)) = data.split_first() else { return };
    let names = ["chapter2.txt", "../escape.txt", "folder/chapter2.md", "nested.zip"];
    let name = names[usize::from(selector) % names.len()];
    let source = archive(&[
        ("chapter1.txt", "Глава 1: Контроль\nТекст".as_bytes()),
        (name, body),
    ]);
    if matches!(name, "../escape.txt" | "nested.zip") {
        assert!(extract_zip_text(&source, "utf-8").is_err());
    } else {
        check(&source, "utf-8");
    }
});
