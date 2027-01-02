use super::*;
use crate::services::chapter_file_import::{fingerprint_for_mode, ChapterImportMode};

fn chapters(count: i32) -> Vec<ImportedChapter> {
    (1..=count)
        .map(|number| ImportedChapter {
            number,
            title: format!("Глава {number} — правка 😀"),
            body: "  Начало\nГлава 999: ложная граница\nПродолжение.\n".into(),
        })
        .collect()
}

fn encode(source: &[ImportedChapter]) -> Vec<u8> {
    let mut bytes = Vec::new();
    assert_eq!(
        write_structured(&mut bytes, source).unwrap(),
        encoded_len(source).unwrap()
    );
    bytes
}

// Deliberately split every field, including UTF-8 scalars, across short reads.
struct ShortReader<'a>(&'a [u8]);
impl Read for ShortReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let limit = out.len().min(7);
        self.0.read(&mut out[..limit])
    }
}

#[test]
fn more_than_1000_exact_chapters_survive_a_stream_and_keep_the_existing_fingerprint() {
    let source = chapters(1501);
    let bytes = encode(&source);
    let decoded = read_structured(ShortReader(&bytes)).unwrap();
    assert_eq!(decoded, source);
    assert_eq!(decoded[500].number, 501);
    assert_eq!(decoded[1500].number, 1501);
    assert_eq!(
        fingerprint_for_mode(ChapterImportMode::ImmediateAppend, 42, &decoded),
        fingerprint_for_mode(ChapterImportMode::ImmediateAppend, 42, &source)
    );
}

#[test]
fn record_length_is_exact_and_false_heading_is_not_parsed() {
    let source = chapters(1);
    let bytes = encode(&source);
    assert_eq!(&bytes[..8], MAGIC);
    assert_eq!(&bytes[8..12], &1_u32.to_be_bytes());
    assert_eq!(&bytes[12..16], &1_i32.to_be_bytes());
    assert_eq!(
        bytes.len(),
        HEADER_BYTES + RECORD_HEADER_BYTES + source[0].title.len() + source[0].body.len()
    );
    let saved = read_structured(bytes.as_slice()).unwrap();
    assert_eq!(saved[0].title, source[0].title);
    assert_eq!(saved[0].body, source[0].body);
    assert!(saved[0].body.starts_with("  "));
    assert!(saved[0].body.ends_with('\n'));
}

#[test]
fn malformed_truncated_and_extra_records_fail_closed() {
    let mut bytes = encode(&chapters(2));
    for end in 0..bytes.len() {
        assert!(
            read_structured(&bytes[..end]).is_err(),
            "accepted {end} bytes"
        );
    }
    bytes.push(0);
    assert_eq!(
        read_structured(bytes.as_slice()),
        Err(StructuredError::InvalidFormat)
    );
    let mut huge = encode(&chapters(1));
    huge[18..22].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(
        read_structured(huge.as_slice()),
        Err(StructuredError::TooLarge)
    );
    let mut invalid_utf8 = encode(&chapters(1));
    invalid_utf8[22] = 0xff;
    assert_eq!(
        read_structured(invalid_utf8.as_slice()),
        Err(StructuredError::InvalidFormat)
    );
}

#[test]
fn invalid_or_duplicate_numbers_never_write_a_partial_payload() {
    let mut source = chapters(2);
    let first_bytes =
        HEADER_BYTES + RECORD_HEADER_BYTES + source[0].title.len() + source[0].body.len();
    let mut bytes = encode(&source);
    bytes[first_bytes..first_bytes + 4].copy_from_slice(&1_i32.to_be_bytes());
    assert_eq!(
        read_structured(bytes.as_slice()),
        Err(StructuredError::DuplicateNumber)
    );
    source[1].number = 1;
    let mut output = Vec::new();
    assert_eq!(
        write_structured(&mut output, &source),
        Err(StructuredError::DuplicateNumber)
    );
    assert!(output.is_empty());
    source[1].number = 1_000_001;
    assert_eq!(encoded_len(&source), Err(StructuredError::InvalidNumber));
    assert_eq!(encoded_len(&[]), Err(StructuredError::Empty));
}

#[test]
fn validates_unicode_title_and_body_bounds_and_aggregate_budget() {
    let mut source = chapters(1);
    source[0].title = "😀".repeat(MAX_TITLE_CHARS);
    source[0].body = "界".repeat(MAX_CHAPTER_CHARS);
    assert_eq!(read_structured(encode(&source).as_slice()).unwrap(), source);
    source[0].body.push('x');
    assert_eq!(encoded_len(&source), Err(StructuredError::TooLarge));
    source[0].body = " \n".into();
    assert_eq!(encoded_len(&source), Err(StructuredError::InvalidBody));
    source[0].body = "a\0b".into();
    assert_eq!(encoded_len(&source), Err(StructuredError::InvalidBody));
    source[0].body = "valid".into();
    source[0].title = "title\nbad".into();
    assert_eq!(encoded_len(&source), Err(StructuredError::InvalidTitle));
    let mut total = MAX_SELECTED_TEXT_BYTES - 1;
    assert!(charge(&mut total, 1).is_ok());
    assert_eq!(charge(&mut total, 1), Err(StructuredError::TooLarge));
    assert_eq!(MAX_STRUCTURED_BYTES, 100_000_012);
}
