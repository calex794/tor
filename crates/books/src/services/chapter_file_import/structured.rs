//! S023 / IMPORT-30MB: exact selected chapters, not another heading parser.
//! The wire format is independent of the source file encoding and layout:
//! magic[8], count:u32, then count records of number:i32, title_len:u16,
//! body_len:u32, title UTF-8 bytes, body UTF-8 bytes (all integers big-endian).
//! The durable source can be read from a stream. No untrusted length may
//! allocate more than one valid chapter; no raw source or body is reparsed.
use super::{ImportedChapter, MAX_CHAPTER_CHARS};
use std::{
    collections::HashSet,
    io::{Read, Write},
};

const MAGIC: &[u8; 8] = b"TORIMP2\0";
const MAX_NUMBER: i32 = 1_000_000;
const MAX_TITLE_CHARS: usize = 200;
const MAX_TITLE_BYTES: usize = MAX_TITLE_CHARS * 4;
const MAX_BODY_BYTES: usize = MAX_CHAPTER_CHARS * 4;
const RECORD_HEADER_BYTES: usize = 10;
const HEADER_BYTES: usize = 12;

/// The local raw TXT limit remains 30,000,000 bytes. Windows-1251 can
/// expand to three UTF-8 bytes per input byte. This separate server budget
/// includes edited titles and selected bodies; it is not a chapter-count cap.
pub const MAX_SELECTED_TEXT_BYTES: usize = 90_000_000;
/// Unique legal chapter numbers give a natural maximum for framing overhead.
pub const MAX_STRUCTURED_BYTES: usize =
    MAX_SELECTED_TEXT_BYTES + RECORD_HEADER_BYTES * MAX_NUMBER as usize + HEADER_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StructuredError {
    Empty,
    InvalidFormat,
    TooLarge,
    InvalidNumber,
    DuplicateNumber,
    InvalidTitle,
    InvalidBody,
    Io,
}

fn charge(total: &mut usize, bytes: usize) -> Result<(), StructuredError> {
    *total = total.checked_add(bytes).ok_or(StructuredError::TooLarge)?;
    if *total > MAX_SELECTED_TEXT_BYTES {
        return Err(StructuredError::TooLarge);
    }
    Ok(())
}

fn validate_count(count: usize) -> Result<(), StructuredError> {
    if count == 0 {
        return Err(StructuredError::Empty);
    }
    // More rows than distinct legal numbers can never form a valid batch.
    // This is the existing numbering domain, not a new import count limit.
    if count > MAX_NUMBER as usize {
        return Err(StructuredError::InvalidNumber);
    }
    Ok(())
}

fn validate_chapter(
    chapter: &ImportedChapter,
    numbers: &mut HashSet<i32>,
) -> Result<(), StructuredError> {
    if !(1..=MAX_NUMBER).contains(&chapter.number) {
        return Err(StructuredError::InvalidNumber);
    }
    if !numbers.insert(chapter.number) {
        return Err(StructuredError::DuplicateNumber);
    }
    if chapter.title.trim().is_empty()
        || chapter.title.chars().count() > MAX_TITLE_CHARS
        || chapter.title.chars().any(char::is_control)
        || chapter.title.contains('\u{fffd}')
    {
        return Err(StructuredError::InvalidTitle);
    }
    if chapter.body.trim().is_empty()
        || chapter.body.contains(['\0', '\u{fffd}', '\r'])
    {
        return Err(StructuredError::InvalidBody);
    }
    if chapter.body.chars().count() > MAX_CHAPTER_CHARS {
        return Err(StructuredError::TooLarge);
    }
    Ok(())
}

/// Returns the exact framed byte length. This is safe to call before any
/// immutable staging write. No change to a chapter's title or body is made.
pub fn encoded_len(chapters: &[ImportedChapter]) -> Result<usize, StructuredError> {
    validate_count(chapters.len())?;
    let mut numbers = HashSet::new();
    let mut total = 0;
    for chapter in chapters {
        validate_chapter(chapter, &mut numbers)?;
        charge(&mut total, chapter.title.len())?;
        charge(&mut total, chapter.body.len())?;
    }
    Ok(HEADER_BYTES + RECORD_HEADER_BYTES * chapters.len() + total)
}

pub fn write_structured(
    mut writer: impl Write,
    chapters: &[ImportedChapter],
) -> Result<usize, StructuredError> {
    let len = encoded_len(chapters)?;
    let count = u32::try_from(chapters.len()).map_err(|_| StructuredError::InvalidNumber)?;
    let mut write = |bytes: &[u8]| writer.write_all(bytes).map_err(|_| StructuredError::Io);
    write(MAGIC)?;
    write(&count.to_be_bytes())?;
    for chapter in chapters {
        let title_len =
            u16::try_from(chapter.title.len()).map_err(|_| StructuredError::InvalidTitle)?;
        let body_len =
            u32::try_from(chapter.body.len()).map_err(|_| StructuredError::TooLarge)?;
        write(&chapter.number.to_be_bytes())?;
        write(&title_len.to_be_bytes())?;
        write(&body_len.to_be_bytes())?;
        write(chapter.title.as_bytes())?;
        write(chapter.body.as_bytes())?;
    }
    Ok(len)
}

fn read_exact<const N: usize>(reader: &mut impl Read) -> Result<[u8; N], StructuredError> {
    let mut bytes = [0; N];
    reader
        .read_exact(&mut bytes)
        .map_err(|_| StructuredError::InvalidFormat)?;
    Ok(bytes)
}

fn read_text(reader: &mut impl Read, len: usize) -> Result<String, StructuredError> {
    let mut bytes = vec![0; len];
    reader
        .read_exact(&mut bytes)
        .map_err(|_| StructuredError::InvalidFormat)?;
    String::from_utf8(bytes).map_err(|_| StructuredError::InvalidFormat)
}

/// Accept only a complete canonical record stream. Reject truncation,
/// duplicate numbers, extra bytes and malformed UTF-8. A valid body's
/// embedded heading-like lines and whitespace survive byte-for-byte.
pub fn read_structured(mut reader: impl Read) -> Result<Vec<ImportedChapter>, StructuredError> {
    if &read_exact::<8>(&mut reader)? != MAGIC {
        return Err(StructuredError::InvalidFormat);
    }
    let count = u32::from_be_bytes(read_exact(&mut reader)?) as usize;
    validate_count(count)?;
    let mut chapters = Vec::new();
    let mut numbers = HashSet::new();
    let mut total = 0;
    for _ in 0..count {
        let number = i32::from_be_bytes(read_exact(&mut reader)?);
        if !(1..=MAX_NUMBER).contains(&number) {
            return Err(StructuredError::InvalidNumber);
        }
        let title_len = usize::from(u16::from_be_bytes(read_exact(&mut reader)?));
        let body_len = u32::from_be_bytes(read_exact(&mut reader)?) as usize;
        if !(1..=MAX_TITLE_BYTES).contains(&title_len) {
            return Err(StructuredError::InvalidTitle);
        }
        if !(1..=MAX_BODY_BYTES).contains(&body_len) {
            return Err(StructuredError::TooLarge);
        }
        // Check the aggregate before allocating either field.
        charge(&mut total, title_len)?;
        charge(&mut total, body_len)?;
        let chapter = ImportedChapter {
            number,
            title: read_text(&mut reader, title_len)?,
            body: read_text(&mut reader, body_len)?,
        };
        validate_chapter(&chapter, &mut numbers)?;
        chapters.push(chapter);
    }
    let mut extra = [0];
    if reader.read(&mut extra).map_err(|_| StructuredError::Io)? != 0 {
        return Err(StructuredError::InvalidFormat);
    }
    Ok(chapters)
}

#[cfg(test)]
mod tests;
