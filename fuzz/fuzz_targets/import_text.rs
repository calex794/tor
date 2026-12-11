//! Exercise the real book import parser and book-bound preview identities.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_books::services::chapter_file_import::{parse_text, valid_filename};
use tor_fuzz::{check_chapters, synthetic_body};

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let parsed = parse_text("synthetic.txt", &text);
    assert_eq!(parsed, parse_text("synthetic.MD", &text));
    assert_eq!(parsed, parse_text("synthetic.txt", &text.replace("\r\n", "\n").replace('\r', "\n")));
    if let Ok(chapters) = parsed {
        check_chapters(&chapters);
    }
    // A compact structured input always reaches successful chapter parsing.
    let number = 1 + i32::from(data.first().copied().unwrap_or_default());
    let body = synthetic_body(data);
    let source = format!("Глава {number}: Alpha\n{body}\n# Глава {}: Beta\nSecond", number + 2);
    let chapters = parse_text("structured.txt", &source).unwrap();
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].number, number);
    assert_eq!(chapters[0].title, format!("Глава {number}: Alpha"));
    assert_eq!(chapters[0].body, body);
    assert_eq!(chapters[1].number, number + 2);
    assert_eq!(chapters[1].title, format!("Глава {}: Beta", number + 2));
    assert_eq!(chapters[1].body, "Second");
    check_chapters(&chapters);
    let known = "Глава 1: Контроль\nТекст";
    assert_eq!(parse_text(&text, known).is_ok(), valid_filename(&text));
});
