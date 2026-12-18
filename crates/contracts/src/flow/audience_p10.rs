//! Bounded shared audience sketch format and estimation. No identity collection.
const P: u32 = 10;
const REGISTERS: usize = 1 << P;
const PAYLOAD: usize = REGISTERS * 3 / 4;
const EXACT_LIMIT: usize = PAYLOAD / 8;
const MAX_RANK: u8 = (65 - P) as u8;
const HEADER: usize = 8;
const FORMAT: u8 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    namespace: u8,
    epoch: u32,
}

impl Scope {
    pub fn new(namespace: u8, epoch: u32) -> Option<Self> {
        (matches!(namespace, 1 | 2) && epoch != 0).then_some(Self { namespace, epoch })
    }
}

#[derive(Clone, Debug)]
enum States {
    Exact(Vec<u64>),
    Dense(Box<[u8; PAYLOAD]>),
}

#[derive(Clone, Debug)]
pub struct AudienceSketch {
    scope: Scope,
    states: States,
}

impl AudienceSketch {
    pub fn new(scope: Scope) -> Self {
        Self {
            scope,
            states: States::Exact(Vec::new()),
        }
    }

    /// Input must already be a permitted uniform hash in this namespace and epoch.
    /// No account ID, cookie or hash authority is accepted or created here.
    pub fn insert(&mut self, hash: u64) {
        let values = match &mut self.states {
            States::Exact(values) => values,
            States::Dense(bytes) => {
                update(bytes, hash);
                return;
            }
        };
        let Err(pos) = values.binary_search(&hash) else {
            return;
        };
        if values.len() < EXACT_LIMIT {
            values.insert(pos, hash);
            return;
        }
        let mut bytes = Box::new([0; PAYLOAD]);
        for &stored in values.iter() {
            update(&mut bytes, stored);
        }
        update(&mut bytes, hash);
        self.states = States::Dense(bytes);
    }

    pub fn merge(&mut self, rhs: &Self) -> bool {
        if self.scope != rhs.scope {
            return false;
        }
        match &rhs.states {
            States::Exact(values) => values.iter().for_each(|&hash| self.insert(hash)),
            States::Dense(rhs) => {
                if let States::Exact(values) = &self.states {
                    let mut dense = rhs.clone();
                    for &hash in values {
                        update(&mut dense, hash);
                    }
                    self.states = States::Dense(dense);
                } else if let States::Dense(lhs) = &mut self.states {
                    for i in 0..REGISTERS {
                        set_max(lhs, i, read(rhs, i));
                    }
                }
            }
        }
        true
    }

    /// Import aggregate register maxima from a trusted database computation.
    /// No individual hashes or identities are required. The result is dense.
    pub fn from_dense_ranks(scope: Scope, ranks: &[i32]) -> Option<Self> {
        if ranks.len() != REGISTERS {
            return None;
        }
        let mut bytes = Box::new([0; PAYLOAD]);
        for (index, &rank) in ranks.iter().enumerate() {
            let rank = u8::try_from(rank).ok()?;
            if rank > MAX_RANK {
                return None;
            }
            set_max(&mut bytes, index, rank);
        }
        Some(Self {
            scope,
            states: States::Dense(bytes),
        })
    }

    /// Even the exact phase is exact only for distinct permitted hash values.
    pub fn estimate(&self) -> f64 {
        let bytes = match &self.states {
            States::Exact(values) => return values.len() as f64,
            States::Dense(bytes) => bytes,
        };
        let (mut zeros, mut sum) = (0_u32, 0.0);
        for i in 0..REGISTERS {
            let rank = read(bytes, i);
            zeros += u32::from(rank == 0);
            sum += 2.0_f64.powi(-i32::from(rank));
        }
        let m = f64::from(1_u32 << P);
        let raw = (0.7213 / (1.0 + 1.079 / m)) * m * m / sum;
        if zeros != 0 && raw <= 2.5 * m {
            m * (m / f64::from(zeros)).ln()
        } else {
            raw
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let kind = u8::from(matches!(self.states, States::Dense(_)));
        let mut out = vec![FORMAT, P as u8, self.scope.namespace, kind];
        out.extend_from_slice(&self.scope.epoch.to_be_bytes());
        match &self.states {
            States::Exact(values) => {
                for hash in values {
                    out.extend_from_slice(&hash.to_be_bytes());
                }
            }
            States::Dense(bytes) => out.extend_from_slice(bytes.as_slice()),
        }
        out
    }

    pub fn decode(encoded: &[u8]) -> Option<Self> {
        let [version, precision, namespace, kind, a, b, c, d] =
            <[u8; HEADER]>::try_from(encoded.get(..HEADER)?).ok()?;
        if version != FORMAT || u32::from(precision) != P {
            return None;
        }
        let scope = Scope::new(namespace, u32::from_be_bytes([a, b, c, d]))?;
        let payload = &encoded[HEADER..];
        let states = match kind {
            0 if payload.len() <= EXACT_LIMIT * 8 && payload.len().is_multiple_of(8) => {
                let mut values = Vec::with_capacity(payload.len() / 8);
                for &chunk in payload.as_chunks::<8>().0 {
                    let value = u64::from_be_bytes(chunk);
                    if values.last().is_some_and(|last| *last >= value) {
                        return None;
                    }
                    values.push(value);
                }
                States::Exact(values)
            }
            1 => {
                let bytes = Box::new(<[u8; PAYLOAD]>::try_from(payload).ok()?);
                if (0..REGISTERS).any(|i| read(&bytes, i) > MAX_RANK) {
                    return None;
                }
                States::Dense(bytes)
            }
            _ => return None,
        };
        Some(Self { scope, states })
    }
}

fn update(bytes: &mut [u8; PAYLOAD], hash: u64) {
    let index = (hash >> (64 - P)) as usize;
    let rank = ((hash << P).leading_zeros() + 1).min(u32::from(MAX_RANK)) as u8;
    set_max(bytes, index, rank);
}

fn read(bytes: &[u8; PAYLOAD], index: usize) -> u8 {
    let bit = index * 6;
    let (at, shift) = (bit / 8, bit % 8);
    let joined = u16::from(bytes[at]) | (u16::from(*bytes.get(at + 1).unwrap_or(&0)) << 8);
    ((joined >> shift) & 63) as u8
}

fn set_max(bytes: &mut [u8; PAYLOAD], index: usize, rank: u8) {
    let old = read(bytes, index);
    if rank <= old {
        return;
    }
    let bit = index * 6;
    let (at, shift) = (bit / 8, bit % 8);
    let flip = u16::from(old ^ rank) << shift;
    bytes[at] ^= flip as u8;
    if shift > 2 {
        bytes[at + 1] ^= (flip >> 8) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(mut v: u64) -> u64 {
        v = (v ^ (v >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        v = (v ^ (v >> 27)).wrapping_mul(0x94d049bb133111eb);
        v ^ (v >> 31)
    }

    #[test]
    fn aggregate_ranks_match_direct_inserts_and_reject_invalid_values() {
        let scope = Scope::new(1, 7).unwrap();
        let mut direct = AudienceSketch::new(scope);
        let mut ranks = vec![0_i32; REGISTERS];
        for i in 0..10_000 {
            let h = hash(i);
            direct.insert(h);
            let index = (h >> 54) as usize;
            let rank = ((h << 10).leading_zeros() + 1).min(55) as i32;
            ranks[index] = ranks[index].max(rank);
        }
        let imported = AudienceSketch::from_dense_ranks(scope, &ranks).unwrap();
        assert_eq!(direct.encode(), imported.encode());
        assert!(AudienceSketch::from_dense_ranks(scope, &ranks[..1023]).is_none());
        ranks[0] = -1;
        assert!(AudienceSketch::from_dense_ranks(scope, &ranks).is_none());
        ranks[0] = 56;
        assert!(AudienceSketch::from_dense_ranks(scope, &ranks).is_none());
        let empty = AudienceSketch::from_dense_ranks(scope, &[0; REGISTERS]).unwrap();
        assert_eq!(empty.estimate(), 0.0);
    }

    #[test]
    fn register_writes_do_not_modify_neighbours() {
        for index in 0..REGISTERS {
            let mut bytes = [0; PAYLOAD];
            if index > 0 {
                set_max(&mut bytes, index - 1, 31);
            }
            if index + 1 < REGISTERS {
                set_max(&mut bytes, index + 1, 45);
            }
            for rank in 1..=MAX_RANK {
                set_max(&mut bytes, index, rank);
                assert_eq!(read(&bytes, index), rank);
                if index > 0 {
                    assert_eq!(read(&bytes, index - 1), 31);
                }
                if index + 1 < REGISTERS {
                    assert_eq!(read(&bytes, index + 1), 45);
                }
            }
            set_max(&mut bytes, index, 1);
            assert_eq!(read(&bytes, index), MAX_RANK);
        }
    }

    #[test]
    fn exact_phase_and_bounded_dense_encoding() {
        let mut sketch = AudienceSketch::new(Scope::new(1, 7).unwrap());
        for i in 0..96 {
            sketch.insert(hash(i));
            sketch.insert(hash(i));
        }
        assert_eq!(sketch.estimate(), 96.0);
        assert!(matches!(sketch.states, States::Exact(_)));
        sketch.insert(hash(96));
        let encoded = sketch.encode();
        assert_eq!(encoded.len(), 776);
        assert_eq!(AudienceSketch::decode(&encoded).unwrap().encode(), encoded);
        assert!(AudienceSketch::decode(&encoded[..encoded.len() - 1]).is_none());
        let mut invalid = encoded;
        invalid[HEADER] |= 63;
        assert!(AudienceSketch::decode(&invalid).is_none());
    }

    #[test]
    fn paired_merge_is_idempotent_and_rejects_scope_changes() {
        let scope = Scope::new(1, 7).unwrap();
        let mut a = AudienceSketch::new(scope);
        let mut b = AudienceSketch::new(scope);
        let mut expected = AudienceSketch::new(scope);
        for i in 1..10_001 {
            let input = hash(i);
            if i < 7000 {
                a.insert(input);
            }
            if i >= 5000 {
                b.insert(input);
            }
            expected.insert(input);
        }
        assert!(a.merge(&b));
        assert_eq!(a.encode(), expected.encode());
        assert!(a.merge(&b));
        for other in [Scope::new(2, 7).unwrap(), Scope::new(1, 8).unwrap()] {
            assert!(!a.merge(&AudienceSketch::new(other)));
        }
        assert_eq!(a.encode(), expected.encode());
        assert!(((a.estimate() - 10_000.0) / 10_000.0).abs() < 0.12);
    }
}
