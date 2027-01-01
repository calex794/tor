use super::*;

fn assert_coverage(layout: &SourceLayout<'_>, source: &str) {
    let mut cursor = 0;
    for index in 0..layout.boundaries().len() {
        let row = layout.candidate(index).unwrap();
        assert_eq!(row.boundary.start, cursor);
        assert_eq!(row.raw, &source[cursor..row.end]);
        cursor = row.end;
    }
    assert_eq!(cursor, source.len());
}

#[test]
fn raw_limit_uses_decimal_mb_and_rejects_one_byte_over() {
    let mut source = vec![b'x'; MAX_TXT_SOURCE_BYTES];
    assert_eq!(
        decode_txt(&source, "utf-8").unwrap().len(),
        MAX_TXT_SOURCE_BYTES
    );
    source.push(b'x');
    assert_eq!(decode_txt(&source, "utf-8"), Err(LayoutError::TooLarge));
}

#[test]
fn strict_encoding_and_canonical_newlines() {
    assert_eq!(
        decode_txt(b"\xef\xbb\xbfChapter 1\r\nbody\rend", "utf-8").unwrap(),
        "Chapter 1\nbody\nend"
    );
    assert_eq!(decode_txt(&[0xc0, 0xe1], "windows-1251").unwrap(), "Аб");
    assert_eq!(
        decode_txt(&[0xff], "utf-8"),
        Err(LayoutError::InvalidEncoding)
    );
    assert_eq!(decode_txt(b"x\0", "utf-8"), Err(LayoutError::InvalidEncoding));
}

#[test]
fn preamble_false_marker_merge_undo_and_edit_keep_full_source() {
    let source = "Вступление\nГлава 1: Название\nТекст\nГлава 99: Ложная граница\nПродолжение\nГлава 2\nКонец";
    let mut layout = SourceLayout::analyze(source, HeadingPattern::Auto).unwrap();
    assert_eq!(layout.boundaries().len(), 4);
    assert!(!layout.boundaries()[0].selected);
    assert_eq!(layout.candidate(0).unwrap().raw, "Вступление\n");
    let first = layout.boundaries()[1].start;
    let false_marker = layout.boundaries()[2].start;
    layout.edit(first, Some(1), "Новое название".into(), true).unwrap();
    assert_coverage(&layout, source);
    layout.merge_with_previous(false_marker).unwrap();
    assert!(layout.candidate(1).unwrap().body.contains("Глава 99: Ложная граница"));
    assert_coverage(&layout, source);
    layout.undo_merge().unwrap();
    assert_eq!(layout.boundaries()[1].title, "Новое название");
    assert_eq!(layout.boundaries()[2].start, false_marker);
    assert_coverage(&layout, source);
    assert_eq!(layout.merge_with_previous(0), Err(LayoutError::FirstBoundary));
}

#[test]
fn manual_split_requires_line_start_and_retains_all_raw_bytes() {
    let source = "Глава 1\nПервый текст\nВторая часть\nКонец";
    let mut layout = SourceLayout::analyze(source, HeadingPattern::Auto).unwrap();
    let start = source.find("Вторая часть").unwrap();
    assert_eq!(
        layout.split_at(start + 1, Some(2), "Глава 2".into(), false),
        Err(LayoutError::InvalidBoundary)
    );
    layout.split_at(start, Some(2), "Глава 2".into(), false).unwrap();
    assert_eq!(layout.candidate(1).unwrap().body, "Вторая часть\nКонец");
    assert_coverage(&layout, source);
    let selected = layout.selected_chapters().unwrap();
    assert_eq!(selected[0].number, 1);
    assert_eq!(selected[1].number, 2);
}

#[test]
fn full_book_import_excludes_occupied_but_keeps_all_candidates() {
    let source: String = (1..=1500).map(|n| format!("Глава {n}\nТекст {n}\n")).collect();
    let mut layout = SourceLayout::analyze(&source, HeadingPattern::Auto).unwrap();
    assert_eq!(layout.boundaries().len(), 1500);
    assert_eq!(layout.selected_chapters().unwrap().len(), 1500);
    let occupied = (1..=1200).collect();
    layout.exclude_occupied(&occupied);
    let chapters = layout.selected_chapters().unwrap();
    assert_eq!(chapters.len(), 300);
    assert_eq!(chapters.first().unwrap().number, 1201);
    assert_eq!(chapters.last().unwrap().number, 1500);
    assert_coverage(&layout, &source);
}

#[test]
fn mixed_patterns_and_numbered_prose_are_explicit() {
    let source = "# Chapter 3: English\nbody\n1. List entry\n=== Глава 7 ===\nТекст";
    let auto = SourceLayout::analyze(source, HeadingPattern::Auto).unwrap();
    assert_eq!(auto.boundaries().len(), 2);
    assert_eq!(auto.boundaries()[1].number, Some(7));
    assert!(auto.candidate(0).unwrap().body.contains("1. List entry"));
    let numbered = SourceLayout::analyze(source, HeadingPattern::Numbered).unwrap();
    assert_eq!(numbered.boundaries().len(), 2);
    assert_eq!(numbered.boundaries()[1].number, Some(1));
}

#[test]
fn oversized_chapter_and_duplicate_number_are_rejected_not_silently_changed() {
    let source = format!("Глава 1\n{}", "я".repeat(MAX_CHAPTER_CHARS + 1));
    let layout = SourceLayout::analyze(&source, HeadingPattern::Auto).unwrap();
    assert_eq!(layout.stats().max_chars, MAX_CHAPTER_CHARS + 1);
    assert_eq!(layout.selected_chapters(), Err(LayoutError::ChapterTooLarge));

    let mut duplicate = SourceLayout::analyze(
        "Глава 1\none\nГлава 1\ntwo",
        HeadingPattern::Auto,
    ).unwrap();
    assert_eq!(duplicate.selected_chapters(), Err(LayoutError::DuplicateNumber));
    let offset = duplicate.boundaries()[1].start;
    duplicate.edit(offset, Some(4), "Глава 4".into(), true).unwrap();
    let selected = duplicate.selected_chapters().unwrap();
    assert_eq!(selected[1].number, 4);
}

#[test]
fn unrecognized_content_is_visible_and_can_be_selected_manually() {
    let source = "No heading here.";
    let mut layout = SourceLayout::analyze(source, HeadingPattern::Auto).unwrap();
    assert_eq!(layout.selected_chapters(), Err(LayoutError::NoSelection));
    assert_coverage(&layout, source);
    layout.edit(0, Some(1), "Глава 1".into(), true).unwrap();
    assert_eq!(layout.selected_chapters().unwrap()[0].body, source);
}
