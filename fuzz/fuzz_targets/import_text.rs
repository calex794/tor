//! Exercise the real book import parser and book-bound preview identities.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_books::services::chapter_file_import::{ImportError, parse_text, valid_filename};
use tor_fuzz::{check_chapters, synthetic_body};

// A rare compact command expands to exact production-size inputs. The
// independently specified thresholds must not follow production constants.
fn check_import_boundary(spec: &[u8]) {
    let byte = |index: usize| spec.get(index).copied().unwrap_or_default();
    let delta = usize::from(byte(1) % 3);
    if byte(0) % 2 == 0 {
        let count = 49_999 + delta;
        let scalar = match byte(2) % 3 {
            0 => "x",
            1 => "界",
            _ => "😀",
        };
        let body = scalar.repeat(count);
        let source = format!("Глава 1: A\n{body}");
        let result = parse_text("boundary.txt", &source);
        if count <= 50_000 {
            let chapters = result.expect("valid chapter scalar boundary");
            assert_eq!(chapters.len(), 1);
            assert_eq!(chapters[0].number, 1);
            assert_eq!(chapters[0].body, body);
        } else {
            assert_eq!(result, Err(ImportError::TooLarge));
        }
    } else {
        let size = 699_999 + delta;
        let mut source = String::new();
        // Full-size nonblank chapter bodies, not just whitespace padding.
        for number in 1..=14 {
            source.push_str(&format!("Глава {number}: A\n"));
            source.push_str(&"x".repeat(49_000));
            source.push('\n');
        }
        source.push_str("Глава 15: A\n");
        let last = "z".repeat(size.checked_sub(source.len()).expect("bounded headers"));
        source.push_str(&last);
        assert_eq!(source.len(), size);
        let result = parse_text("boundary.txt", &source);
        if size <= 700_000 {
            let chapters = result.expect("valid total byte boundary");
            assert_eq!(chapters.len(), 15);
            for (index, chapter) in chapters.iter().enumerate() {
                assert_eq!(chapter.number, i32::try_from(index + 1).unwrap());
                if index == 14 {
                    assert_eq!(chapter.body, last);
                } else {
                    assert_eq!(chapter.body.len(), 49_000);
                    assert!(chapter.body.bytes().all(|b| b == b'x'));
                }
            }
        } else {
            assert_eq!(result, Err(ImportError::TooLarge));
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if let Some(spec) = data.strip_prefix(b"FZB:") {
        check_import_boundary(spec);
        return;
    }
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
