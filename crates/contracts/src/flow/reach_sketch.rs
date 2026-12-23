//! Resource-first approximate reach. Pure sketch only; no collection authority.
//! Inputs must be uniform server-derived hashes, not raw account/browser IDs.
//! The caller owns eligibility, metric/namespace, key epochs and retention.
use std::{error::Error, fmt};

const HEADER: usize = 13;
const VERSION: u8 = 1;
const SPARSE: u8 = 0;
const DENSE: u8 = 1;
const MASK: u16 = 63;
const MIN_PRECISION: u8 = 7;
const MAX_PRECISION: u8 = 10;
const MAX_RANK: usize = 58;

pub const DEFAULT_REACH_PRECISION: u8 = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReachError {
    Precision,
    Incompatible,
    InvalidEncoding,
}

impl fmt::Display for ReachError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl Error for ReachError {}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Registers {
    Sparse(Vec<u16>),
    Dense(Box<[u8]>),
}

/// Register-max sketch, with no retained full hashes.
/// The non-secret domain tag must uniquely identify the compatible hash
/// algorithm, key epoch and audience namespace. Scope eligibility is external.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReachSketch {
    precision: u8,
    domain: u64,
    registers: Registers,
}

impl ReachSketch {
    pub fn new(precision: u8, domain: u64) -> Result<Self, ReachError> {
        if !(MIN_PRECISION..=MAX_PRECISION).contains(&precision) {
            return Err(ReachError::Precision);
        }
        Ok(Self {
            precision,
            domain,
            registers: Registers::Sparse(Vec::new()),
        })
    }

    pub fn precision(&self) -> u8 {
        self.precision
    }

    /// Compatibility tag for a caller-owned hash namespace and epoch.
    pub fn domain(&self) -> u64 {
        self.domain
    }

    /// Import ordered register maxima (low-bit index, remaining high-bit rank).
    /// The caller must establish the same hash domain. No identities are retained.
    pub fn from_ranks(precision: u8, domain: u64, ranks: &[i32]) -> Result<Self, ReachError> {
        let mut sketch = Self::new(precision, domain)?;
        if ranks.len() != sketch.count()
            || ranks
                .iter()
                .any(|&rank| rank < 0 || rank > i32::from(sketch.max_rank()))
        {
            return Err(ReachError::InvalidEncoding);
        }
        for (index, &rank) in ranks.iter().enumerate() {
            if rank != 0 {
                sketch.insert_rank(index, rank as u8);
            }
        }
        Ok(sketch)
    }

    fn count(&self) -> usize {
        1usize << self.precision
    }

    fn dense_bytes(&self) -> usize {
        self.count() * 3 / 4
    }

    fn max_rank(&self) -> u8 {
        65 - self.precision
    }

    /// Payload allocation only; excludes the struct, allocator/map overhead
    /// and temporary buffers. A worker must account for those separately.
    pub fn allocated_payload_bytes(&self) -> usize {
        match &self.registers {
            Registers::Sparse(entries) => entries.capacity() * 2,
            Registers::Dense(bytes) => bytes.len(),
        }
    }

    pub fn encoded_len(&self) -> usize {
        HEADER
            + match &self.registers {
                Registers::Sparse(entries) => entries.len() * 2,
                Registers::Dense(bytes) => bytes.len(),
            }
    }

    /// True only when a register increases. Duplicate hashes are idempotent.
    pub fn insert_hash(&mut self, hash: u64) -> bool {
        let index = (hash & ((1u64 << self.precision) - 1)) as usize;
        let rank = ((hash >> self.precision).leading_zeros() - u32::from(self.precision) + 1) as u8;
        self.insert_rank(index, rank)
    }

    fn insert_rank(&mut self, index: usize, rank: u8) -> bool {
        let dense_bytes = self.dense_bytes();
        match &mut self.registers {
            Registers::Dense(bytes) => {
                if read_rank(bytes, index) >= rank {
                    return false;
                }
                write_rank(bytes, index, rank);
            }
            Registers::Sparse(entries) => {
                let key = (index as u16) << 6;
                match entries.binary_search_by_key(&key, |entry| entry & !MASK) {
                    Ok(pos) => {
                        if entries[pos] & MASK >= u16::from(rank) {
                            return false;
                        }
                        entries[pos] = key | u16::from(rank);
                    }
                    Err(pos) => {
                        if (entries.len() + 1) * 2 >= dense_bytes {
                            let mut bytes = vec![0; dense_bytes].into_boxed_slice();
                            for &entry in entries.iter() {
                                write_rank(
                                    &mut bytes,
                                    usize::from(entry >> 6),
                                    (entry & MASK) as u8,
                                );
                            }
                            write_rank(&mut bytes, index, rank);
                            self.registers = Registers::Dense(bytes);
                        } else {
                            // Bound sparse capacity by the dense payload size.
                            if entries.len() == entries.capacity() {
                                let target =
                                    (entries.capacity() * 2).max(1).min(dense_bytes / 2 - 1);
                                entries.reserve_exact(target - entries.len());
                            }
                            entries.insert(pos, key | u16::from(rank));
                        }
                    }
                }
            }
        }
        true
    }

    fn for_each_nonzero(&self, mut visit: impl FnMut(usize, u8)) {
        match &self.registers {
            Registers::Sparse(entries) => {
                for &entry in entries {
                    visit(usize::from(entry >> 6), (entry & MASK) as u8);
                }
            }
            Registers::Dense(bytes) => {
                for index in 0..self.count() {
                    let rank = read_rank(bytes, index);
                    if rank != 0 {
                        visit(index, rank);
                    }
                }
            }
        }
    }

    /// No mutation on incompatible input. Compatible unions use register maxima.
    pub fn merge(&mut self, other: &Self) -> Result<bool, ReachError> {
        if self.precision != other.precision || self.domain != other.domain {
            return Err(ReachError::Incompatible);
        }
        let mut changed = false;
        other.for_each_nonzero(|index, rank| changed |= self.insert_rank(index, rank));
        Ok(changed)
    }

    /// Each occupied register requires at least one distinct input.
    /// Use this conservative lower bound for small-cell suppression.
    pub fn occupied_registers(&self) -> u16 {
        let mut count = 0;
        self.for_each_nonzero(|_, _| count += 1);
        count
    }

    /// Ertl histogram estimator. None denotes saturation/unavailable, not zero.
    pub fn estimate(&self) -> Option<f64> {
        let m = f64::from(1u16 << self.precision);
        let mut hist = [0u16; MAX_RANK + 1];
        hist[0] = 1u16 << self.precision;
        self.for_each_nonzero(|_, rank| {
            hist[0] -= 1;
            hist[usize::from(rank)] += 1;
        });
        if f64::from(hist[0]) == m {
            return Some(0.0);
        }
        let last = usize::from(self.max_rank());
        let mut z = m * tau(1.0 - f64::from(hist[last]) / m);
        for &count in hist[1..last].iter().rev() {
            z = (z + f64::from(count)) * 0.5;
        }
        z += m * sigma(f64::from(hist[0]) / m);
        let estimate = m * m / (2.0 * std::f64::consts::LN_2 * z);
        estimate.is_finite().then_some(estimate)
    }

    /// Canonical wire: TH, version, p, representation, u64 BE domain, payload.
    /// Sparse entries are u16 BE (index << 6 | rank); dense ranks are packed
    /// consecutively in little-bit order, four 6-bit registers per three bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        let mode = match &self.registers {
            Registers::Sparse(_) => SPARSE,
            Registers::Dense(_) => DENSE,
        };
        out.extend_from_slice(&[b'T', b'H', VERSION, self.precision, mode]);
        out.extend_from_slice(&self.domain.to_be_bytes());
        match &self.registers {
            Registers::Sparse(entries) => {
                for entry in entries {
                    out.extend_from_slice(&entry.to_be_bytes());
                }
            }
            Registers::Dense(bytes) => out.extend_from_slice(bytes),
        }
        out
    }

    /// Validate size and all values before allocating any register payload.
    pub fn decode(input: &[u8]) -> Result<Self, ReachError> {
        if input.len() < HEADER || input[..3] != [b'T', b'H', VERSION] {
            return Err(ReachError::InvalidEncoding);
        }
        let domain = u64::from_be_bytes(
            input[5..HEADER]
                .try_into()
                .map_err(|_| ReachError::InvalidEncoding)?,
        );
        let mut sketch = Self::new(input[3], domain)?;
        let payload = &input[HEADER..];
        let dense_bytes = sketch.dense_bytes();
        match input[4] {
            SPARSE => {
                if payload.len() >= dense_bytes || !payload.len().is_multiple_of(2) {
                    return Err(ReachError::InvalidEncoding);
                }
                let (pairs, _) = payload.as_chunks::<2>();
                let mut previous = None;
                for &pair in pairs {
                    let entry = u16::from_be_bytes(pair);
                    let index = usize::from(entry >> 6);
                    let rank = (entry & MASK) as u8;
                    if index >= sketch.count()
                        || rank == 0
                        || rank > sketch.max_rank()
                        || previous.is_some_and(|prev| prev >= index)
                    {
                        return Err(ReachError::InvalidEncoding);
                    }
                    previous = Some(index);
                }
                sketch.registers =
                    Registers::Sparse(pairs.iter().copied().map(u16::from_be_bytes).collect());
            }
            DENSE => {
                if payload.len() != dense_bytes {
                    return Err(ReachError::InvalidEncoding);
                }
                let mut occupied = 0;
                for index in 0..sketch.count() {
                    let rank = read_rank(payload, index);
                    if rank > sketch.max_rank() {
                        return Err(ReachError::InvalidEncoding);
                    }
                    occupied += usize::from(rank != 0);
                }
                if occupied * 2 < dense_bytes {
                    return Err(ReachError::InvalidEncoding);
                }
                sketch.registers = Registers::Dense(payload.into());
            }
            _ => return Err(ReachError::InvalidEncoding),
        }
        Ok(sketch)
    }
}

fn read_rank(bytes: &[u8], index: usize) -> u8 {
    let bit = index * 6;
    let shift = bit % 8;
    let offset = bit / 8;
    let high = if shift > 2 { bytes[offset + 1] } else { 0 };
    ((u16::from_le_bytes([bytes[offset], high]) >> shift) & MASK) as u8
}

fn write_rank(bytes: &mut [u8], index: usize, rank: u8) {
    let bit = index * 6;
    let shift = bit % 8;
    let offset = bit / 8;
    let high = if shift > 2 { bytes[offset + 1] } else { 0 };
    let word = u16::from_le_bytes([bytes[offset], high]);
    let [low, high] = ((word & !(MASK << shift)) | (u16::from(rank) << shift)).to_le_bytes();
    bytes[offset] = low;
    if shift > 2 {
        bytes[offset + 1] = high;
    }
}

fn sigma(mut x: f64) -> f64 {
    if x == 1.0 {
        return f64::INFINITY;
    }
    let mut y = 1.0;
    let mut z = x;
    loop {
        x *= x;
        let previous = z;
        z += x * y;
        y *= 2.0;
        if z == previous {
            return z;
        }
    }
}

fn tau(mut x: f64) -> f64 {
    if x == 0.0 || x == 1.0 {
        return 0.0;
    }
    let mut y = 1.0;
    let mut z = 1.0 - x;
    loop {
        x = x.sqrt();
        y *= 0.5;
        let previous = z;
        z -= (1.0 - x).powi(2) * y;
        if z == previous {
            return z / 3.0;
        }
    }
}

#[cfg(test)]
mod tests;
