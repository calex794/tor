//! S023 / IMPORT-30MB: immutable canonical text and an editable boundary plan.
//! This is a pure service. A staged source and its plan must be bound to the
//! owner, book, source hash and revision by the eventual persistence adapter.
use super::{ImportedChapter, MAX_CHAPTER_CHARS};
use encoding_rs::WINDOWS_1251;
use std::{borrow::Cow, collections::HashSet};

pub const MAX_TXT_SOURCE_BYTES: usize = 30_000_000;
// Windows-1251 can expand to three UTF-8 bytes per input byte.
// Canonical text is separately bounded; this does not increase the raw limit.
pub const MAX_CANONICAL_TXT_BYTES: usize = MAX_TXT_SOURCE_BYTES * 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutError {
    EmptySource,
    TooLarge,
    InvalidEncoding,
    InvalidBoundary,
    FirstBoundary,
    NothingToUndo,
    NoSelection,
    InvalidNumber,
    DuplicateNumber,
    InvalidTitle,
    EmptyBody,
    ChapterTooLarge,
}

pub fn decode_txt(bytes: &[u8], encoding: &str) -> Result<String, LayoutError> {
    if bytes.is_empty() {
        return Err(LayoutError::EmptySource);
    }
    if bytes.len() > MAX_TXT_SOURCE_BYTES {
        return Err(LayoutError::TooLarge);
    }
    let decoded = match encoding {
        "utf-8" => Cow::Borrowed(
            std::str::from_utf8(bytes).map_err(|_| LayoutError::InvalidEncoding)?,
        ),
        "windows-1251" => WINDOWS_1251
            .decode_without_bom_handling_and_without_replacement(bytes)
            .ok_or(LayoutError::InvalidEncoding)?,
        _ => return Err(LayoutError::InvalidEncoding),
    };
    let decoded = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded);
    let canonical = decoded.replace("\r\n", "\n").replace('\r', "\n");
    validate_source(&canonical)?;
    Ok(canonical)
}

fn validate_source(source: &str) -> Result<(), LayoutError> {
    if source.len() > MAX_CANONICAL_TXT_BYTES {
        return Err(LayoutError::TooLarge);
    }
    if source.contains('\0') || source.contains('\u{fffd}') || source.contains('\r') {
        return Err(LayoutError::InvalidEncoding);
    }
    if source.trim().is_empty() {
        return Err(LayoutError::EmptySource);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeadingPattern {
    Auto,
    Russian,
    English,
    Numbered,
}

fn after_keyword<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let count = keyword.chars().count();
    let end = line.char_indices().nth(count)?.0;
    let (prefix, rest) = line.split_at(end);
    if prefix.to_lowercase() == keyword
        && rest.chars().next().is_some_and(char::is_whitespace)
    {
        Some(rest.trim_start())
    } else {
        None
    }
}

// Number-only headings are opt-in: prose with a numbered list is not a
// chapter delimiter by default. A suspicious heading remains a candidate,
// so invalid numbers and long titles can be corrected before confirmation.
fn detect(line: &str, pattern: HeadingPattern) -> Option<(Option<i32>, String)> {
    let title = line
        .trim()
        .trim_matches('=')
        .trim()
        .trim_start_matches('#')
        .trim();
    let rest = match pattern {
        HeadingPattern::Auto => {
            after_keyword(title, "глава").or_else(|| after_keyword(title, "chapter"))?
        }
        HeadingPattern::Russian => after_keyword(title, "глава")?,
        HeadingPattern::English => after_keyword(title, "chapter")?,
        HeadingPattern::Numbered => title,
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let tail = rest[digits..].trim_start();
    let separator = tail
        .chars()
        .next()
        .is_some_and(|ch| matches!(ch, ':' | '.' | ')' | '-' | '–' | '—'));
    if pattern == HeadingPattern::Numbered && !separator {
        return None;
    }
    if !tail.is_empty() && !separator {
        return None;
    }
    Some((rest[..digits].parse().ok(), title.to_owned()))
}

#[derive(Clone)]
pub struct Boundary {
    pub start: usize,
    pub body_start: usize,
    pub number: Option<i32>,
    pub title: String,
    pub selected: bool,
}

pub struct Candidate<'a> {
    pub boundary: &'a Boundary,
    pub end: usize,
    // Includes the original heading, even when the displayed title changes.
    pub raw: &'a str,
    pub body: &'a str,
}

#[derive(Debug, Eq, PartialEq)]
pub struct LayoutStats {
    pub count: usize,
    pub min_chars: usize,
    pub max_chars: usize,
    pub total_chars: usize,
}

pub struct SourceLayout<'a> {
    source: &'a str,
    boundaries: Vec<Boundary>,
    removed: Vec<Boundary>,
}

impl<'a> SourceLayout<'a> {
    pub fn analyze(source: &'a str, pattern: HeadingPattern) -> Result<Self, LayoutError> {
        validate_source(source)?;
        let mut boundaries = Vec::new();
        let mut offset = 0;
        for line in source.split_inclusive('\n') {
            if let Some((number, title)) = detect(line, pattern) {
                boundaries.push(Boundary {
                    start: offset,
                    body_start: offset + line.len(),
                    number,
                    title,
                    selected: true,
                });
            }
            offset += line.len();
        }
        // Never silently discard material before the first recognized heading.
        // Leave this fragment visible and require an explicit inclusion choice.
        if boundaries.first().is_none_or(|first| first.start != 0) {
            boundaries.insert(
                0,
                Boundary {
                    start: 0,
                    body_start: 0,
                    number: None,
                    title: "Начало / Предисловие".to_owned(),
                    selected: false,
                },
            );
        }
        Ok(Self {
            source,
            boundaries,
            removed: Vec::new(),
        })
    }

    pub fn boundaries(&self) -> &[Boundary] {
        &self.boundaries
    }

    pub fn candidate(&self, index: usize) -> Option<Candidate<'_>> {
        let boundary = self.boundaries.get(index)?;
        let end = self
            .boundaries
            .get(index + 1)
            .map_or(self.source.len(), |next| next.start);
        Some(Candidate {
            boundary,
            end,
            raw: &self.source[boundary.start..end],
            body: &self.source[boundary.body_start..end],
        })
    }

    pub fn stats(&self) -> LayoutStats {
        let mut stats = LayoutStats {
            count: self.boundaries.len(),
            min_chars: usize::MAX,
            max_chars: 0,
            total_chars: 0,
        };
        for index in 0..stats.count {
            let count = self.candidate(index).expect("known boundary").body.chars().count();
            stats.min_chars = stats.min_chars.min(count);
            stats.max_chars = stats.max_chars.max(count);
            stats.total_chars += count;
        }
        stats
    }

    fn index(&self, start: usize) -> Result<usize, LayoutError> {
        self.boundaries
            .binary_search_by_key(&start, |boundary| boundary.start)
            .map_err(|_| LayoutError::InvalidBoundary)
    }

    pub fn edit(
        &mut self,
        start: usize,
        number: Option<i32>,
        title: String,
        selected: bool,
    ) -> Result<(), LayoutError> {
        let index = self.index(start)?;
        let boundary = &mut self.boundaries[index];
        boundary.number = number;
        boundary.title = title;
        boundary.selected = selected;
        Ok(())
    }

    // Book authority supplies every occupied number, including tombstones.
    // This is a default selection, not a permission check at commit time.
    pub fn exclude_occupied(&mut self, occupied: &HashSet<i32>) {
        for boundary in &mut self.boundaries {
            if boundary.number.is_some_and(|number| occupied.contains(&number)) {
                boundary.selected = false;
            }
        }
    }

    // A stable source offset, not a sorted table row, identifies a boundary.
    // Only physical line starts may become a new chapter delimiter.
    pub fn split_at(
        &mut self,
        start: usize,
        number: Option<i32>,
        title: String,
        use_line_as_heading: bool,
    ) -> Result<(), LayoutError> {
        if start == 0
            || start >= self.source.len()
            || !self.source.is_char_boundary(start)
            || self.source.as_bytes()[start - 1] != b'\n'
        {
            return Err(LayoutError::InvalidBoundary);
        }
        let index = match self.boundaries.binary_search_by_key(&start, |row| row.start) {
            Ok(_) => return Err(LayoutError::InvalidBoundary),
            Err(index) => index,
        };
        let body_start = if use_line_as_heading {
            self.source[start..].find('\n').map_or(self.source.len(), |end| start + end + 1)
        } else {
            start
        };
        self.boundaries.insert(
            index,
            Boundary {
                start,
                body_start,
                number,
                title,
                selected: true,
            },
        );
        Ok(())
    }

    pub fn merge_with_previous(&mut self, start: usize) -> Result<(), LayoutError> {
        let index = self.index(start)?;
        if index == 0 {
            return Err(LayoutError::FirstBoundary);
        }
        self.removed.push(self.boundaries.remove(index));
        Ok(())
    }

    pub fn undo_merge(&mut self) -> Result<(), LayoutError> {
        let boundary = self.removed.last().ok_or(LayoutError::NothingToUndo)?;
        let index = match self.boundaries.binary_search_by_key(&boundary.start, |row| row.start) {
            Ok(_) => return Err(LayoutError::InvalidBoundary),
            Err(index) => index,
        };
        self.boundaries
            .insert(index, self.removed.pop().expect("checked undo"));
        Ok(())
    }

    /// Build only the explicitly selected chapters. No count cap, truncation,
    /// sorting or silent renumbering. Body whitespace is retained as decoded.
    /// The caller still enforces the book's append and publication policies.
    pub fn selected_chapters(&self) -> Result<Vec<ImportedChapter>, LayoutError> {
        let mut chapters = Vec::new();
        let mut numbers = HashSet::new();
        for index in 0..self.boundaries.len() {
            let candidate = self.candidate(index).expect("known boundary");
            let boundary = candidate.boundary;
            if !boundary.selected {
                continue;
            }
            let number = boundary
                .number
                .filter(|number| (1..=1_000_000).contains(number))
                .ok_or(LayoutError::InvalidNumber)?;
            if !numbers.insert(number) {
                return Err(LayoutError::DuplicateNumber);
            }
            if boundary.title.trim().is_empty()
                || boundary.title.chars().count() > 200
                || boundary.title.chars().any(char::is_control)
            {
                return Err(LayoutError::InvalidTitle);
            }
            if candidate.body.trim().is_empty() {
                return Err(LayoutError::EmptyBody);
            }
            if candidate.body.chars().count() > MAX_CHAPTER_CHARS {
                return Err(LayoutError::ChapterTooLarge);
            }
            chapters.push(ImportedChapter {
                number,
                title: boundary.title.clone(),
                body: candidate.body.to_owned(),
            });
        }
        if chapters.is_empty() {
            return Err(LayoutError::NoSelection);
        }
        Ok(chapters)
    }
}

#[cfg(test)]
mod tests;
