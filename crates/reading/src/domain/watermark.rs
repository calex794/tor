//! Experimental representation-only watermark. No HTTP, storage or ACL authority.
//! Both v1 carriers are candidates; nothing in this module enables delivery.
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::ops::Range;

mod alignment;
mod projection;
pub use alignment::FragmentError;
pub use projection::MarkedText;

const MARK: char = '\u{200b}';
const MARK_BYTES: usize = 3;
pub const CODE_BITS: usize = 128;
const MAX_REPETITIONS: usize = 3;
const MAX_MARKS: usize = CODE_BITS * MAX_REPETITIONS;
const MAX_SOURCE_CHARS: usize = 100_000;
const MAX_SOURCE_BYTES: usize = 400_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Scheme {
    SingleV1 = 1,
    PairedV1 = 2,
}

impl Scheme {
    fn width(self) -> usize {
        match self {
            Self::SingleV1 => 1,
            Self::PairedV1 => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidScope,
    InvalidLimits,
    SourceTooLarge,
    SchemeMismatch,
    InvalidAlignment,
}

#[derive(Clone, Copy)]
pub struct Scope {
    pub key_version: u32,
    pub account_id: u64,
    pub chapter_id: u64,
    pub version_id: u64,
}

// Deliberately no Debug, serde or exposed key/identity fields. The caller owns
// key provisioning and retention. A separate purpose key is required.
pub struct Fingerprint {
    scheme: Scheme,
    code: [u8; CODE_BITS / 8],
}

impl Fingerprint {
    pub fn derive(key: &[u8; 32], scope: Scope, scheme: Scheme) -> Result<Self, Error> {
        if scope.key_version == 0
            || scope.account_id == 0
            || scope.chapter_id == 0
            || scope.version_id == 0
        {
            return Err(Error::InvalidScope);
        }
        let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("fixed HMAC key size");
        mac.update(b"TOR\0content-protection\0watermark\0v1\0");
        mac.update(&[scheme as u8]);
        mac.update(&scope.key_version.to_be_bytes());
        mac.update(&scope.account_id.to_be_bytes());
        mac.update(&scope.chapter_id.to_be_bytes());
        mac.update(&scope.version_id.to_be_bytes());
        let tag = mac.finalize().into_bytes();
        let mut code = [0; CODE_BITS / 8];
        code.copy_from_slice(&tag[..CODE_BITS / 8]);
        Ok(Self { scheme, code })
    }

    fn bit(&self, index: usize) -> bool {
        self.code[index / 8] & (0x80 >> (index % 8)) != 0
    }
}

#[derive(Clone, Copy)]
pub struct Limits {
    pub max_chars: usize,
    pub max_bytes: usize,
    pub max_insertions: usize,
}

impl Limits {
    /// Preserve current reader wire ceilings. At the limit no mark is inserted.
    pub const READER: Self = Self {
        max_chars: 50_000,
        max_bytes: 200_000,
        max_insertions: MAX_MARKS,
    };

    /// Offline benchmarks only. Not a new publication or reader wire limit.
    pub const LAB: Self = Self {
        max_chars: MAX_SOURCE_CHARS + MAX_MARKS,
        max_bytes: MAX_SOURCE_BYTES + MARK_BYTES * MAX_MARKS,
        max_insertions: MAX_MARKS,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capacity {
    pub eligible_spaces: usize,
    pub independent_bits: usize,
    pub repetitions: usize,
    pub insertion_ceiling: usize,
}

#[derive(Clone, Copy)]
struct Carrier {
    byte: usize,
    utf16: usize,
}

struct Slot {
    bit: usize,
    first: Carrier,
    second: Option<Carrier>,
}

/// A deterministic, account-independent selection for one exact plain-text
/// block. Never pass Markdown, HTML, URLs, image markers or unverified text.
pub struct Layout<'a> {
    source: &'a str,
    scheme: Scheme,
    capacity: Capacity,
    slots: Vec<Slot>,
    source_utf16: usize,
}

impl<'a> Layout<'a> {
    pub fn new(source: &'a str, scheme: Scheme, limits: Limits) -> Result<Self, Error> {
        if limits.max_chars > Limits::LAB.max_chars
            || limits.max_bytes > Limits::LAB.max_bytes
            || limits.max_insertions > MAX_MARKS
        {
            return Err(Error::InvalidLimits);
        }
        if source.len() > limits.max_bytes || source.len() > MAX_SOURCE_BYTES {
            return Err(Error::SourceTooLarge);
        }
        let mut candidates = Vec::new();
        let mut chars = source.char_indices().peekable();
        let mut previous: Option<char> = None;
        let mut count = 0;
        let mut utf16 = 0;
        while let Some((byte, ch)) = chars.next() {
            count += 1;
            utf16 += ch.len_utf16();
            // Conservative subset: only one ordinary internal space flanked
            // by alphanumerics. Never place next to original format controls,
            // punctuation, tabs, line breaks or an adjacent ordinary space.
            if ch == ' '
                && previous.is_some_and(char::is_alphanumeric)
                && chars.peek().is_some_and(|(_, next)| next.is_alphanumeric())
            {
                candidates.push(Carrier {
                    byte: byte + 1,
                    utf16,
                });
            }
            previous = Some(ch);
        }
        if count > limits.max_chars || count > MAX_SOURCE_CHARS {
            return Err(Error::SourceTooLarge);
        }
        let units = candidates.len() / scheme.width();
        let budget = units
            .min(limits.max_insertions)
            .min(limits.max_chars - count)
            .min((limits.max_bytes - source.len()) / MARK_BYTES);
        let bits = CODE_BITS.min(budget);
        let repetitions = budget.checked_div(bits).unwrap_or(0).min(MAX_REPETITIONS);
        let total = bits * repetitions;
        let mut slots = Vec::with_capacity(total);
        for index in 0..total {
            // Spread disjoint slots over the whole eligible layout. Pairs use
            // consecutive eligible spaces, independent of account or key.
            let i = (index * units / total) * scheme.width();
            slots.push(Slot {
                bit: index % bits,
                first: candidates[i],
                second: (scheme == Scheme::PairedV1).then(|| candidates[i + 1]),
            });
        }
        Ok(Self {
            source,
            scheme,
            capacity: Capacity {
                eligible_spaces: candidates.len(),
                independent_bits: bits,
                repetitions,
                insertion_ceiling: total,
            },
            slots,
            source_utf16: utf16,
        })
    }

    pub fn capacity(&self) -> Capacity {
        self.capacity
    }

    /// O(n), at most 384 inserted scalar values. The canonical bytes are not
    /// changed, stored or rehashed by the watermark. An empty/partial capacity
    /// is an explicit result, not a successful attribution.
    pub fn encode(&self, fingerprint: &Fingerprint) -> Result<MarkedText, Error> {
        if fingerprint.scheme != self.scheme {
            return Err(Error::SchemeMismatch);
        }
        let mut text = String::with_capacity(self.source.len() + self.slots.len() * MARK_BYTES);
        let mut inserted = Vec::with_capacity(self.slots.len());
        let mut cursor = 0;
        for slot in &self.slots {
            let bit = fingerprint.bit(slot.bit);
            let carrier = match (bit, slot.second) {
                (false, None) => continue,
                (true, Some(second)) => second,
                _ => slot.first,
            };
            text.push_str(&self.source[cursor..carrier.byte]);
            inserted.push(carrier.utf16 + inserted.len());
            text.push(MARK);
            cursor = carrier.byte;
        }
        text.push_str(&self.source[cursor..]);
        Ok(MarkedText::new(text, inserted, self.source_utf16))
    }

    pub fn observe(&self, observed: &str) -> Result<Evidence, Error> {
        self.observe_aligned(0..self.source.len(), observed)
    }

    /// Known canonical UTF-8 byte alignment only. The fragment must preserve
    /// exact source characters. Accept optional marks only at selected spaces.
    /// A pair that straddles the interval contributes no bit. Unknown,
    /// ambiguous or edited alignment needs a separate bounded investigation.
    pub fn observe_aligned(&self, range: Range<usize>, observed: &str) -> Result<Evidence, Error> {
        let source = self
            .source
            .get(range.clone())
            .ok_or(Error::InvalidAlignment)?;
        if observed.len() > source.len() + self.slots.len() * MARK_BYTES {
            return Err(Error::InvalidAlignment);
        }
        let mut cursor = range.start;
        let mut rest = observed;
        let mut evidence = Evidence {
            scheme: self.scheme,
            bits: [BitEvidence::Unknown; CODE_BITS],
            planned: self.capacity.independent_bits,
        };
        for slot in &self.slots {
            let mut read = |carrier: Carrier| -> Result<Option<bool>, Error> {
                if carrier.byte <= range.start || carrier.byte > range.end {
                    return Ok(None);
                }
                rest = rest
                    .strip_prefix(&self.source[cursor..carrier.byte])
                    .ok_or(Error::InvalidAlignment)?;
                cursor = carrier.byte;
                if let Some(after) = rest.strip_prefix(MARK) {
                    rest = after;
                    Ok(Some(true))
                } else {
                    Ok(Some(false))
                }
            };
            let first = read(slot.first)?;
            let second = match slot.second {
                Some(carrier) => read(carrier)?,
                None => None,
            };
            let vote = match (self.scheme, first, second) {
                (Scheme::PairedV1, Some(true), Some(false)) => BitEvidence::Zero,
                (Scheme::PairedV1, Some(false), Some(true)) => BitEvidence::One,
                (Scheme::PairedV1, Some(true), Some(true)) => BitEvidence::Conflict,
                (Scheme::SingleV1, Some(true), _) => BitEvidence::One,
                _ => BitEvidence::Unknown,
            };
            evidence.bits[slot.bit] = evidence.bits[slot.bit].merge(vote);
        }
        if rest != &self.source[cursor..range.end] {
            return Err(Error::InvalidAlignment);
        }
        Ok(evidence)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BitEvidence {
    Unknown,
    Zero,
    One,
    Conflict,
}

impl BitEvidence {
    fn merge(self, next: Self) -> Self {
        match (self, next) {
            (Self::Unknown, value) | (value, Self::Unknown) => value,
            (left, right) if left == right => left,
            _ => Self::Conflict,
        }
    }
}

pub struct Evidence {
    scheme: Scheme,
    bits: [BitEvidence; CODE_BITS],
    planned: usize,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PairComparison {
    pub matching: usize,
    pub mismatching: usize,
    pub erased: usize,
    pub conflicting: usize,
}

impl Evidence {
    pub fn bit(&self, index: usize) -> Option<BitEvidence> {
        (index < self.planned).then(|| self.bits[index])
    }

    /// Positives from the single-position candidate are presence-biased.
    /// Never count absent single marks as trustworthy zero bits.
    pub fn positive_observations(&self) -> usize {
        self.bits[..self.planned]
            .iter()
            .filter(|&&value| value == BitEvidence::One)
            .count()
    }

    /// Counts independent bit positions once, no matter how many repetitions.
    /// Contradictory repetitions remain conflicts, not majority votes.
    /// No identity decision or p-value is produced here.
    pub fn compare_pair(&self, fingerprint: &Fingerprint) -> Option<PairComparison> {
        if self.scheme != Scheme::PairedV1 || fingerprint.scheme != self.scheme {
            return None;
        }
        let mut result = PairComparison::default();
        for (index, &bit) in self.bits[..self.planned].iter().enumerate() {
            match bit {
                BitEvidence::Unknown => result.erased += 1,
                BitEvidence::Conflict => result.conflicting += 1,
                BitEvidence::Zero if !fingerprint.bit(index) => result.matching += 1,
                BitEvidence::One if fingerprint.bit(index) => result.matching += 1,
                _ => result.mismatching += 1,
            }
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests;
