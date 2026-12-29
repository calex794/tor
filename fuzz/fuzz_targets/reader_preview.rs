//! Restricted Markdown output and bounded guest projection invariants.
#![no_main]
use libfuzzer_sys::fuzz_target;
use tor_contracts::{
    guest_prefix::{
        GuestPrefix, excerpt_from_projection,
    },
    reader_text::{render, render_protected},
};

fn check_text(text: &str, protected: bool) {
    assert!(!text.contains('>'));
    if protected {
        assert!(
            text.chars()
                .all(|ch| ch.is_whitespace() || ch == '\u{e000}')
        );
    }
}

fn check_html(mut html: &str, source: &str, protected: bool) {
    let limit = source.encode_utf16().count();
    let mut stack = Vec::new();
    while let Some((text, rest)) = html.split_once('<') {
        check_text(text, protected);
        let (tag, tail) = rest.split_once('>').expect("closed generated HTML tag");
        html = tail;
        if let Some(close) = tag.strip_prefix('/') {
            assert_eq!(stack.pop(), Some(close));
            continue;
        }
        let name = if let Some(offset) = tag
            .strip_prefix("span data-md-start=\"")
            .and_then(|value| value.strip_suffix('"'))
        {
            assert!(offset.parse::<usize>().unwrap() <= limit);
            "span"
        } else if let Some(href) = tag
            .strip_prefix("a href=\"")
            .and_then(|value| value.strip_suffix("\" rel=\"nofollow noopener noreferrer\""))
        {
            assert!(!protected);
            // The renderer escapes ampersands; decode one layer, not recursively.
            let raw = href.replace("&amp;", "&");
            assert!(raw.len() <= 2048);
            assert!(!raw.chars().any(|ch| ch.is_control() || ch.is_whitespace()
                || matches!(ch, '<' | '>' | '"' | '\'' | '\\' | '{' | '}' | '\u{60}')));
            if let Some(authority) = raw.strip_prefix("https://").or_else(|| raw.strip_prefix("http://")) {
                let host = authority.split(['/', '?', '#']).next().unwrap();
                assert!(!host.is_empty() && !host.starts_with('.') && !host.contains('@'));
            } else {
                assert!(raw.starts_with('#') || (raw.starts_with('/') && !raw.starts_with("//")));
            }
            "a"
        } else {
            assert!(matches!(
                tag,
                "p" | "ul" | "ol" | "li" | "blockquote" | "pre" | "code" | "strong" | "em"
                    | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            ));
            tag
        };
        stack.push(name);
    }
    check_text(html, protected);
    assert!(stack.is_empty());
}

fn preview(source: &str, percent: u8) {
    if let Ok(projection) = GuestPrefix::from_source(source) {
        let total = projection.visible_scalar_count();
        let prefix = projection.maximum_prefix();
        assert!(prefix.len() <= 8_000);
        assert!(prefix.chars().count() <= 2_000);
        assert!(prefix.chars().count() <= total / 2);
        for allowed in [10, 20, 30, 50] {
            let excerpt = projection.excerpt(allowed).unwrap();
            assert!(prefix.starts_with(excerpt));
            assert!(excerpt.chars().count() <= total * usize::from(allowed) / 100);
            assert_eq!(
                excerpt_from_projection(prefix, total, allowed),
                Some(excerpt)
            );
        }
        assert_eq!(
            projection.excerpt(percent).is_ok(),
            matches!(percent, 10 | 20 | 30 | 50)
        );
    }
    if let Some(excerpt) = excerpt_from_projection(source, 50_000, percent) {
        assert!(matches!(percent, 10 | 20 | 30 | 50));
        assert!(source.starts_with(excerpt));
        assert!(excerpt.len() <= 8_000);
        assert!(excerpt.chars().count() <= 2_000);
    }
}

// For unformatted plain synthetic text the visible projection is exact,
// not just an upper bound copied from the implementation.
fn check_plain_prefix(spec: &[u8]) {
    let count = 3_999 + usize::from(spec.first().copied().unwrap_or_default() % 3);
    let scalar = if spec.get(1).copied().unwrap_or_default() % 2 == 0 { "x" } else { "😀" };
    let source = scalar.repeat(count);
    let projection = GuestPrefix::from_source(&source).unwrap();
    assert_eq!(projection.visible_scalar_count(), count);
    assert_eq!(projection.maximum_prefix(), scalar.repeat((count / 2).min(2_000)));
    for percent in [10_u8, 20, 30, 50] {
        let expected = scalar.repeat((count * usize::from(percent) / 100).min(2_000));
        assert_eq!(projection.excerpt(percent).unwrap(), expected);
        assert_eq!(excerpt_from_projection(projection.maximum_prefix(), count, percent),
                   Some(expected.as_str()));
    }
    // Check the whole finite percentage domain on a known valid projection.
    // In particular, 40 must not become an authorized guest percentage.
    for percent in 0..=u8::MAX {
        if !matches!(percent, 10 | 20 | 30 | 50) {
            assert!(projection.excerpt(percent).is_err());
            assert!(excerpt_from_projection(projection.maximum_prefix(), count, percent).is_none());
        }
    }
    let too_long = scalar.repeat(2_001);
    assert!(excerpt_from_projection(&too_long, 10_000, 50).is_none());
}

fuzz_target!(|data: &[u8]| {
    if let Some(spec) = data.strip_prefix(b"FZG:") {
        check_plain_prefix(spec);
        return;
    }
    let source = String::from_utf8_lossy(data);
    check_html(&render(&source), &source, false);
    let protected = render_protected(&source, &|_| Some('\u{e000}')).unwrap();
    check_html(&protected, &source, true);
    preview(&source, data.first().copied().unwrap_or_default());
});
