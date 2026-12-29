//! Known-insertion UTF-16 projection, independent of later extraction guesses.
use super::MARK;
use std::ops::Range;

pub struct MarkedText {
    text: String,
    inserted: Vec<usize>,
    source_utf16: usize,
}

impl MarkedText {
    pub(super) fn new(text: String, inserted: Vec<usize>, source_utf16: usize) -> Self {
        Self {
            text,
            inserted,
            source_utf16,
        }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn insertions(&self) -> usize {
        self.inserted.len()
    }

    pub fn source_utf16_len(&self) -> usize {
        self.source_utf16
    }

    pub fn display_utf16_len(&self) -> usize {
        self.source_utf16 + self.inserted.len()
    }

    /// Only actual recorded insertions are removed, not genuine U+200B.
    pub fn restore(&self) -> String {
        let mut result = String::with_capacity(self.text.len() - self.inserted.len() * 3);
        let mut inserted = self.inserted.iter().copied().peekable();
        let mut offset = 0;
        for ch in self.text.chars() {
            if inserted.peek() == Some(&offset) {
                debug_assert_eq!(ch, MARK);
                inserted.next();
            } else {
                result.push(ch);
            }
            offset += ch.len_utf16();
        }
        result
    }

    fn scalar_boundary(&self, offset: usize) -> bool {
        if offset > self.display_utf16_len() {
            return false;
        }
        let mut at = 0;
        for ch in self.text.chars() {
            if at >= offset {
                return at == offset;
            }
            at += ch.len_utf16();
        }
        at == offset
    }

    /// Return the original UTF-16 offset or None for a split surrogate,
    /// out-of-range index, or invalid display boundary. Both edges of an
    /// inserted mark refer to the same canonical coordinate.
    pub fn project_offset(&self, offset: usize) -> Option<usize> {
        if !self.scalar_boundary(offset) {
            return None;
        }
        Some(offset - self.inserted.partition_point(|&mark| mark < offset))
    }

    /// A range containing only added marks cannot be a canonical citation.
    pub fn project_range(&self, range: Range<usize>) -> Option<Range<usize>> {
        if range.start >= range.end {
            return None;
        }
        let start = self.project_offset(range.start)?;
        let end = self.project_offset(range.end)?;
        (start < end).then_some(start..end)
    }

    #[cfg(test)]
    pub(super) fn positions(&self) -> &[usize] {
        &self.inserted
    }
}
