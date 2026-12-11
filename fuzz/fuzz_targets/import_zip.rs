//! Raw container mutation plus valid CRC/offsets around mutated chapter content.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_books::services::{
    chapter_file_import::{parse_text, MAX_IMPORT_BYTES},
    zip_import::extract_zip_text,
};
use tor_fuzz::{archive, check_chapters};

fn check(source: &[u8], encoding: &str) {
    let decoded = extract_zip_text(source, encoding);
    assert_eq!(decoded, extract_zip_text(source, encoding));
    if let Ok(text) = decoded {
        assert!(text.len() <= MAX_IMPORT_BYTES);
        check_chapters(&parse_text("assembled.txt", &text).expect("accepted complete chapters"));
    }
}

fuzz_target!(|data: &[u8]| {
    check(data, "utf-8");
    check(data, "windows-1251");
    assert!(extract_zip_text(data, "unsupported-encoding").is_err());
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
