//! Exercise the real book import parser and book-bound preview identities.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_books::services::chapter_file_import::{parse_text, valid_filename};
use tor_fuzz::check_chapters;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let parsed = parse_text("synthetic.txt", &text);
    assert_eq!(parsed, parse_text("synthetic.MD", &text));
    assert_eq!(parsed, parse_text("synthetic.txt", &text.replace("\r\n", "\n").replace('\r', "\n")));
    if let Ok(chapters) = parsed {
        check_chapters(&chapters);
    }
    let known = "Глава 1: Контроль\nТекст";
    assert_eq!(parse_text(&text, known).is_ok(), valid_filename(&text));
});
