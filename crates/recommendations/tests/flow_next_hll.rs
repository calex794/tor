//! Synthetic FLOW-NEXT HLL-02. No runtime, accounts, PG or production hashing.
use std::collections::BTreeSet;

const VERSION: u8 = 1;
const HEADER: usize = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Key {
    precision: u8,
    namespace: u8,
    epoch: u32,
}

impl Key {
    fn valid(self) -> bool {
        matches!(self.precision, 12 | 14) && matches!(self.namespace, 1 | 2) && self.epoch != 0
    }

    fn width(self) -> usize {
        1 << self.precision
    }

    fn sparse_limit(self) -> usize {
        self.width() * 3 / 4 / 8
    }

    fn max_rank(self) -> u8 {
        65 - self.precision
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum State {
    Sparse(BTreeSet<u64>),
    Dense(Vec<u8>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Sketch {
    key: Key,
    state: State,
}

fn update(key: Key, registers: &mut [u8], hash: u64) {
    let index = usize::try_from(hash >> (64 - key.precision)).unwrap();
    let rank = (hash << key.precision)
        .leading_zeros()
        .saturating_add(1)
        .min(u32::from(key.max_rank()));
    registers[index] = registers[index].max(u8::try_from(rank).unwrap());
}

impl Sketch {
    fn new(key: Key) -> Result<Self, &'static str> {
        if !key.valid() {
            return Err("unsupported key");
        }
        Ok(Self {
            key,
            state: State::Sparse(BTreeSet::new()),
        })
    }

    fn promote(&mut self) {
        if let State::Sparse(values) = &self.state {
            let mut registers = vec![0; self.key.width()];
            for &hash in values {
                update(self.key, &mut registers, hash);
            }
            self.state = State::Dense(registers);
        }
    }

    fn insert(&mut self, hash: u64) {
        match &mut self.state {
            State::Sparse(values) => {
                values.insert(hash);
                if values.len() > self.key.sparse_limit() {
                    self.promote();
                }
            }
            State::Dense(registers) => update(self.key, registers, hash),
        }
    }

    fn merge(&mut self, other: &Self) -> Result<(), &'static str> {
        if self.key != other.key {
            return Err("incompatible precision, namespace or epoch");
        }
        match &other.state {
            State::Sparse(values) => {
                for &hash in values {
                    self.insert(hash);
                }
            }
            State::Dense(source) => {
                self.promote();
                if let State::Dense(target) = &mut self.state {
                    for (left, right) in target.iter_mut().zip(source) {
                        *left = (*left).max(*right);
                    }
                }
            }
        }
        Ok(())
    }

    fn estimate(&self) -> f64 {
        match &self.state {
            State::Sparse(values) => f64::from(u32::try_from(values.len()).unwrap()),
            State::Dense(registers) => {
                let m = f64::from(u32::try_from(registers.len()).unwrap());
                let zeros = f64::from(
                    u32::try_from(registers.iter().filter(|&&rank| rank == 0).count()).unwrap(),
                );
                let harmonic = registers
                    .iter()
                    .map(|&rank| 2_f64.powi(-i32::from(rank)))
                    .sum::<f64>();
                let raw = (0.7213 / (1.0 + 1.079 / m)) * m * m / harmonic;
                if zeros > 0.0 && raw <= 2.5 * m {
                    m * (m / zeros).ln()
                } else {
                    raw
                }
            }
        }
    }

    fn encode(&self) -> Vec<u8> {
        let kind = u8::from(matches!(&self.state, State::Dense(_)));
        let mut out = vec![VERSION, self.key.precision, self.key.namespace, kind];
        out.extend_from_slice(&self.key.epoch.to_be_bytes());
        match &self.state {
            State::Sparse(values) => {
                for &hash in values {
                    out.extend_from_slice(&hash.to_be_bytes());
                }
            }
            State::Dense(registers) => {
                for chunk in registers.as_chunks::<4>().0 {
                    let word = u32::from(chunk[0])
                        | (u32::from(chunk[1]) << 6)
                        | (u32::from(chunk[2]) << 12)
                        | (u32::from(chunk[3]) << 18);
                    out.extend_from_slice(&word.to_le_bytes()[..3]);
                }
            }
        }
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        let head = bytes.get(..HEADER).ok_or("short header")?;
        if head[0] != VERSION {
            return Err("version");
        }
        let key = Key {
            precision: head[1],
            namespace: head[2],
            epoch: u32::from_be_bytes(head[4..8].try_into().unwrap()),
        };
        let mut sketch = Self::new(key)?;
        let payload = &bytes[HEADER..];
        match head[3] {
            0 => {
                let (chunks, rest) = payload.as_chunks::<8>();
                if !rest.is_empty() || chunks.len() > key.sparse_limit() {
                    return Err("sparse length");
                }
                let mut values = BTreeSet::new();
                let mut previous = None;
                for chunk in chunks {
                    let hash = u64::from_be_bytes(*chunk);
                    if previous.is_some_and(|last| last >= hash) {
                        return Err("noncanonical sparse");
                    }
                    previous = Some(hash);
                    values.insert(hash);
                }
                sketch.state = State::Sparse(values);
            }
            1 => {
                if payload.len() != key.width() * 3 / 4 {
                    return Err("dense length");
                }
                let mut registers = Vec::with_capacity(key.width());
                for chunk in payload.as_chunks::<3>().0 {
                    let word = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], 0]);
                    for shift in [0, 6, 12, 18] {
                        let rank = u8::try_from((word >> shift) & 63).unwrap();
                        if rank > key.max_rank() {
                            return Err("rank");
                        }
                        registers.push(rank);
                    }
                }
                sketch.state = State::Dense(registers);
            }
            _ => return Err("representation"),
        }
        Ok(sketch)
    }
}

// SplitMix permutation only for deterministic synthetic IDs. NOT a production
// identity hash, anonymity mechanism, or evidence of actual visitor accuracy.
fn synthetic(id: u64, seed: u64) -> u64 {
    let mut value = id.wrapping_add(seed.wrapping_mul(0x9e3779b97f4a7c15));
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

fn key(precision: u8) -> Key {
    Key {
        precision,
        namespace: 1,
        epoch: 7,
    }
}

fn from_range(key: Key, range: std::ops::Range<u64>, seed: u64) -> Sketch {
    let mut sketch = Sketch::new(key).unwrap();
    for id in range {
        sketch.insert(synthetic(id, seed));
    }
    sketch
}

#[test]
fn empty_sparse_promotion_and_rank_boundaries() {
    for p in [12, 14] {
        let key = key(p);
        let mut sketch = Sketch::new(key).unwrap();
        assert_eq!(sketch.estimate(), 0.0);
        assert_eq!(sketch.encode().len(), HEADER);
        assert_eq!(Sketch::decode(&sketch.encode()).unwrap(), sketch);
        for id in 0..u64::try_from(key.sparse_limit()).unwrap() {
            sketch.insert(synthetic(id, 1));
            sketch.insert(synthetic(id, 1));
        }
        assert!(matches!(&sketch.state, State::Sparse(_)));
        assert_eq!(
            sketch.estimate(),
            f64::from(u32::try_from(key.sparse_limit()).unwrap())
        );
        assert_eq!(Sketch::decode(&sketch.encode()).unwrap(), sketch);
        sketch.insert(synthetic(u64::try_from(key.sparse_limit()).unwrap(), 1));
        assert!(matches!(&sketch.state, State::Dense(_)));
        assert_eq!(sketch.encode().len(), HEADER + key.width() * 3 / 4);
        assert_eq!(Sketch::decode(&sketch.encode()).unwrap(), sketch);
        let mut registers = vec![0; key.width()];
        update(key, &mut registers, 0);
        update(key, &mut registers, u64::MAX);
        assert_eq!(registers[0], key.max_rank());
        assert_eq!(registers[key.width() - 1], 1);
    }
}

#[test]
fn overlap_union_order_replay_and_compatibility() {
    for p in [12, 14] {
        let key = key(p);
        // Overlap includes both repeated and distinct original synthetic IDs.
        let mut sparse = from_range(key, 0..64, 4);
        let dense = from_range(key, 32..20_000, 4);
        let third = from_range(key, 15_000..25_000, 4);
        let expected = from_range(key, 0..25_000, 4);
        let mut reverse = third.clone();
        reverse.merge(&dense).unwrap();
        reverse.merge(&sparse).unwrap();
        sparse.merge(&dense).unwrap();
        sparse.merge(&third).unwrap();
        sparse.merge(&third).unwrap();
        assert_eq!(sparse, expected);
        assert_eq!(reverse, expected);
        assert_eq!(Sketch::decode(&reverse.encode()).unwrap(), expected);
        for incompatible in [
            Key { epoch: 8, ..key },
            Key {
                namespace: 2,
                ..key
            },
            Key {
                precision: if p == 12 { 14 } else { 12 },
                ..key
            },
        ] {
            let other = from_range(incompatible, 0..100, 4);
            assert!(sparse.merge(&other).is_err());
            assert_eq!(sparse, expected);
        }
        let mut a = from_range(key, 0..50, 1);
        let b = from_range(key, 20..80, 1);
        a.merge(&b).unwrap();
        assert_eq!(a, from_range(key, 0..80, 1));
    }
}

#[test]
fn malformed_and_noncanonical_encodings() {
    for p in [12, 14] {
        let key = key(p);
        let dense = from_range(key, 0..20_000, 7).encode();
        for end in 0..dense.len() {
            assert!(Sketch::decode(&dense[..end]).is_err());
        }
        let mut trailing = dense.clone();
        trailing.push(0);
        assert!(Sketch::decode(&trailing).is_err());
        let mut invalid_rank = dense.clone();
        invalid_rank[HEADER] |= 63;
        assert!(Sketch::decode(&invalid_rank).is_err());
        for (index, bad) in [(0, 0), (1, 63), (2, 0), (3, 2)] {
            let mut invalid = dense.clone();
            invalid[index] = bad;
            assert!(Sketch::decode(&invalid).is_err());
        }
        let mut no_epoch = dense.clone();
        no_epoch[4..8].fill(0);
        assert!(Sketch::decode(&no_epoch).is_err());
        let sparse = from_range(key, 0..20, 7).encode();
        let mut duplicate = sparse.clone();
        let first = sparse[HEADER..HEADER + 8].to_vec();
        duplicate[HEADER + 8..HEADER + 16].copy_from_slice(&first);
        assert!(Sketch::decode(&duplicate).is_err());
        let mut reversed = sparse.clone();
        reversed[HEADER..HEADER + 8].copy_from_slice(&sparse[HEADER + 8..HEADER + 16]);
        reversed[HEADER + 8..HEADER + 16].copy_from_slice(&first);
        assert!(Sketch::decode(&reversed).is_err());
        assert!(Sketch::decode(&sparse[..sparse.len() - 1]).is_err());
        let mut oversized = sparse[..HEADER].to_vec();
        oversized.resize(HEADER + (key.sparse_limit() + 1) * 8, 0);
        assert!(Sketch::decode(&oversized).is_err());
    }
}

#[test]
fn empirical_error_against_independent_original_id_set() {
    use std::collections::HashSet;
    use std::io::Write;

    for p in [12, 14] {
        let key = key(p);
        let rse = 1.04 / f64::from(u32::try_from(key.width()).unwrap()).sqrt();
        for n in [64_u32, 512, 2_000, 10_000, 50_000, 100_000] {
            let mut squared = 0.0;
            let mut worst = 0.0_f64;
            for seed in 1..=32 {
                let mut sketch = Sketch::new(key).unwrap();
                let mut oracle = HashSet::new();
                // Repeated visits interleaved with distinct original identities.
                for id in 0..u64::from(n) {
                    for visit in [id, id / 3] {
                        oracle.insert(visit);
                        sketch.insert(synthetic(visit, seed));
                    }
                }
                let exact = f64::from(u32::try_from(oracle.len()).unwrap());
                assert_eq!(exact, f64::from(n));
                let error = (sketch.estimate() - exact) / exact;
                squared += error * error;
                worst = worst.max(error.abs());
            }
            let rmse = (squared / 32.0).sqrt();
            // Broad deterministic engineering guard, not a confidence guarantee.
            assert!(rmse <= 3.0 * rse, "p={p} n={n} rmse={rmse}");
            assert!(worst <= 6.0 * rse, "p={p} n={n} worst={worst}");
            writeln!(
                std::io::stdout().lock(),
                "FLOW_HLL_SYNTHETIC p={p} n={n} seeds=32 rmse={rmse:.6} worst={worst:.6}"
            )
            .unwrap();
        }
    }
}
