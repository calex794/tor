use super::*;

fn sketch(p: u8) -> ReachSketch {
    ReachSketch::new(p, 42).unwrap()
}

// SplitMix64 is a deterministic permutation for synthetic test fixtures only.
// Production input is not generated with this function.
fn mixed(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

#[test]
fn empty_and_small_sketches_have_bounded_payload() {
    for p in 7..=10 {
        let mut h = sketch(p);
        assert_eq!(h.estimate(), Some(0.0));
        assert_eq!(h.allocated_payload_bytes(), 0);
        assert_eq!(h.encoded_len(), HEADER);
        assert!(h.insert_hash(1 << 63));
        assert!(!h.insert_hash(1 << 63));
        assert_eq!(h.encoded_len(), HEADER + 2);
        let estimate = h.estimate().unwrap();
        assert!((estimate - 1.0).abs() < 0.02);
        let threshold = h.dense_bytes() / 2;
        for index in 1..threshold - 1 {
            h.insert_hash((1 << 63) | index as u64);
            assert!(matches!(h.registers, Registers::Sparse(_)));
            assert!(h.allocated_payload_bytes() <= h.dense_bytes());
        }
        h.insert_hash((1 << 63) | (threshold - 1) as u64);
        assert!(matches!(h.registers, Registers::Dense(_)));
        assert_eq!(h.allocated_payload_bytes(), 3 * (1usize << p) / 4);
        assert_eq!(h.encoded_len(), HEADER + h.dense_bytes());
        assert_eq!(ReachSketch::decode(&h.encode()).unwrap(), h);
    }
    assert_eq!(ReachSketch::new(6, 42), Err(ReachError::Precision));
    assert_eq!(ReachSketch::new(11, 42), Err(ReachError::Precision));
}

#[test]
fn rank_boundaries_and_saturation() {
    for p in 7..=10 {
        let mut h = sketch(p);
        h.insert_hash(1 << 63);
        h.insert_hash(1 | (1 << p));
        h.insert_hash(2);
        let mut ranks = Vec::new();
        h.for_each_nonzero(|index, rank| ranks.push((index, rank)));
        assert_eq!(ranks, [(0, 1), (1, 64 - p), (2, 65 - p)]);
        for index in 0..1u64 << p {
            h.insert_hash(index);
        }
        assert_eq!(h.estimate(), None);
        assert_eq!(ReachSketch::decode(&h.encode()).unwrap(), h);
    }
}

#[test]
fn packed_registers_match_unpacked_oracle() {
    let mut bytes = [0; 12];
    let mut oracle = [0; 16];
    for index in 0..oracle.len() {
        for rank in 0..64 {
            write_rank(&mut bytes, index, rank);
            oracle[index] = rank;
            for (i, &expected) in oracle.iter().enumerate() {
                assert_eq!(read_rank(&bytes, i), expected);
            }
        }
    }
}

#[test]
fn canonical_wire_golden_vectors() {
    let mut h = sketch(8);
    h.insert_hash((1 << 63) | 2);
    h.insert_hash(5);
    let golden = [b'T', b'H', 1, 8, 0, 0, 0, 0, 0, 0, 0, 0, 42, 0, 129, 1, 121];
    assert_eq!(h.encode(), golden);
    assert_eq!(ReachSketch::decode(&golden).unwrap(), h);

    let mut bytes = [0; 3];
    for (index, rank) in [1, 2, 3, 4].into_iter().enumerate() {
        write_rank(&mut bytes, index, rank);
    }
    assert_eq!(bytes, [0x81, 0x30, 0x10]);
}

#[test]
fn unions_equal_independent_register_maxima_and_are_idempotent() {
    for p in 7..=10 {
        for size in [0u64, 1, 12, 100, 1_000, 10_000] {
            let mut all = sketch(p);
            let mut a = sketch(p);
            let mut b = sketch(p);
            let mut c = sketch(p);
            let mut oracle = vec![0u8; 1usize << p];
            for i in 0..size {
                let hash = mixed(i);
                // Independent string-bit oracle, avoiding the implementation's
                // shifts and leading_zeros rank calculation.
                let bits = format!("{hash:064b}");
                let cut = 64 - usize::from(p);
                let index = usize::from_str_radix(&bits[cut..], 2).unwrap();
                let rank = bits[..cut].bytes().take_while(|&b| b == b'0').count() + 1;
                oracle[index] = oracle[index].max(rank as u8);
                all.insert_hash(hash);
                if i % 2 == 0 {
                    a.insert_hash(hash);
                } else {
                    b.insert_hash(hash);
                }
                if i % 3 == 0 {
                    c.insert_hash(hash);
                }
            }
            let mut from_sketch = vec![0; oracle.len()];
            all.for_each_nonzero(|index, rank| from_sketch[index] = rank);
            assert_eq!(from_sketch, oracle);
            a.merge(&b).unwrap();
            a.merge(&c).unwrap();
            assert_eq!(a.encode(), all.encode());
            assert!(!a.merge(&all).unwrap());
            c.merge(&b).unwrap();
            c.merge(&a).unwrap();
            assert_eq!(c.encode(), all.encode());
            assert_eq!(ReachSketch::decode(&all.encode()).unwrap(), all);
        }
    }
}

#[test]
fn incompatible_merges_do_not_mutate() {
    let mut h = sketch(8);
    h.insert_hash(3);
    let saved = h.encode();
    assert_eq!(h.merge(&sketch(9)), Err(ReachError::Incompatible));
    let other = ReachSketch::new(8, 43).unwrap();
    assert_eq!(h.merge(&other), Err(ReachError::Incompatible));
    assert_eq!(h.encode(), saved);
}

#[test]
fn malformed_or_noncanonical_inputs_are_rejected() {
    let mut h = sketch(8);
    h.insert_hash(3);
    h.insert_hash(4);
    let valid = h.encode();
    for len in 0..HEADER {
        assert!(ReachSketch::decode(&valid[..len]).is_err());
    }
    for (offset, value) in [(0, 0), (2, 2), (3, 255), (4, 2)] {
        let mut bad = valid.clone();
        bad[offset] = value;
        assert!(ReachSketch::decode(&bad).is_err());
    }
    let mut odd = valid.clone();
    odd.push(0);
    assert!(ReachSketch::decode(&odd).is_err());
    let mut duplicate = valid.clone();
    duplicate[HEADER + 2..].copy_from_slice(&valid[HEADER..HEADER + 2]);
    assert!(ReachSketch::decode(&duplicate).is_err());
    let mut unordered = valid.clone();
    unordered[HEADER..HEADER + 2].copy_from_slice(&valid[HEADER + 2..]);
    unordered[HEADER + 2..].copy_from_slice(&valid[HEADER..HEADER + 2]);
    assert!(ReachSketch::decode(&unordered).is_err());
    for entry in [0u16, 63, 256 << 6 | 1] {
        let mut bad = valid[..HEADER].to_vec();
        bad.extend_from_slice(&entry.to_be_bytes());
        assert!(ReachSketch::decode(&bad).is_err());
    }

    let mut dense = valid[..HEADER].to_vec();
    dense[4] = DENSE;
    dense.resize(HEADER + 192, 0);
    assert!(ReachSketch::decode(&dense).is_err());
    dense[HEADER..].fill(255);
    assert!(ReachSketch::decode(&dense).is_err());
    dense.resize(HEADER + 1_000_000, 0);
    assert!(ReachSketch::decode(&dense).is_err());
}

#[test]
fn deterministic_p8_accuracy_smoke() {
    let mut squared = [0.0; 4];
    let sizes = [25u32, 100, 1_000, 10_000];
    for seed in 0..64u64 {
        let mut h = sketch(DEFAULT_REACH_PRECISION);
        let mut offset = 0;
        for (index, size) in sizes.into_iter().enumerate() {
            for i in offset..size {
                h.insert_hash(mixed((seed << 32) | u64::from(i)));
            }
            offset = size;
            let relative = h.estimate().unwrap() / f64::from(size) - 1.0;
            squared[index] += relative * relative;
        }
    }
    for (index, sum) in squared.into_iter().enumerate() {
        let rmse = (sum / 64.0_f64).sqrt();
        assert!(rmse <= 0.10, "n={} RMSE={rmse}", sizes[index]);
    }
}

#[test]
fn aggregate_rank_import_matches_direct_and_rejects_bad_inputs() {
    for p in 7..=10 {
        for size in [0, 1, 25, 100, 1_000, 10_000] {
            let mut direct = sketch(p);
            let mut ranks = vec![0_i32; 1usize << p];
            for i in 0..size {
                let hash = mixed(i);
                direct.insert_hash(hash);
                let bits = format!("{hash:064b}");
                let cut = 64 - usize::from(p);
                let index = usize::from_str_radix(&bits[cut..], 2).unwrap();
                let rank = bits[..cut].bytes().take_while(|&b| b == b'0').count() + 1;
                ranks[index] = ranks[index].max(rank as i32);
            }
            assert_eq!(ReachSketch::from_ranks(p, 42, &ranks).unwrap(), direct);
            assert!(ReachSketch::from_ranks(p, 42, &ranks[1..]).is_err());
            ranks[0] = -1;
            assert!(ReachSketch::from_ranks(p, 42, &ranks).is_err());
            ranks[0] = 66 - i32::from(p);
            assert!(ReachSketch::from_ranks(p, 42, &ranks).is_err());
        }
    }
}
