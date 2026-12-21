//! Bounded exact alignment of fragments with unknown canonical offsets.
//! Strip the experimental carrier for location search only; evidence is
//! always extracted against the unmodified canonical bytes.
use super::{Error, Evidence, Layout, MARK, MARK_BYTES};
use std::borrow::Cow;
use std::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FragmentError {
    Empty,
    TooLarge,
    NotFound,
    Ambiguous,
    InvalidEvidence(Error),
}

fn without_marks(text: &str) -> Cow<'_, str> {
    if text.contains(MARK) {
        Cow::Owned(text.replace(MARK, ""))
    } else {
        Cow::Borrowed(text)
    }
}

/// Map an exact carrier-free range back to canonical UTF-8 bytes. Genuine
/// source controls inside the range remain intact; ambiguous edge controls
/// are not silently assigned to either side of the fragment.
fn canonical_range(
    source: &str,
    normalized: Range<usize>,
) -> Result<Range<usize>, FragmentError> {
    if !source.contains(MARK) {
        return Ok(normalized);
    }
    let mut at = 0;
    let mut start = None;
    for (byte, ch) in source.char_indices() {
        if ch == MARK {
            continue;
        }
        if at == normalized.start {
            start = Some(byte);
        }
        at += ch.len_utf8();
        if at == normalized.end {
            let start = start.ok_or(FragmentError::NotFound)?;
            let end = byte + ch.len_utf8();
            if source[..start].ends_with(MARK) || source[end..].starts_with(MARK) {
                return Err(FragmentError::Ambiguous);
            }
            return Ok(start..end);
        }
    }
    Err(FragmentError::NotFound)
}

impl Layout<'_> {
    /// Unknown-offset exact fragment recovery. At most two substring searches
    /// and one canonical mapping pass; input and allocation are bounded by
    /// the already validated layout. Repeated matches (including overlaps)
    /// fail closed, regardless of the account or the observed mark pattern.
    /// No Unicode normalization, fuzzy matching or identity claim.
    pub fn observe_fragment(
        &self,
        observed: &str,
    ) -> Result<(Range<usize>, Evidence), FragmentError> {
        if observed.len() > self.source.len() + self.slots.len() * MARK_BYTES {
            return Err(FragmentError::TooLarge);
        }
        let needle = without_marks(observed);
        let first = needle.chars().next().ok_or(FragmentError::Empty)?;
        let haystack = without_marks(self.source);
        let start = haystack
            .find(needle.as_ref())
            .ok_or(FragmentError::NotFound)?;
        if haystack[start + first.len_utf8()..].contains(needle.as_ref()) {
            return Err(FragmentError::Ambiguous);
        }
        let range = canonical_range(self.source, start..start + needle.len())?;
        let evidence = self
            .observe_aligned(range.clone(), observed)
            .map_err(FragmentError::InvalidEvidence)?;
        Ok((range, evidence))
    }
}
