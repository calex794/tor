//! Test-only independent reader of the FLOW-NEXT browser wire vector.
use tor_contracts::exposure::{VIEWABLE_DURATION_MS, VIEWABLE_PERCENT};

pub(crate) fn decode(bytes: &[u8], count: u8) -> Option<(u16, Vec<[bool; 3]>)> {
    if !(1..=128).contains(&count) || bytes.len() > 596 {
        return None;
    }
    let n = usize::from(count);
    let width = n.div_ceil(8);
    let header = bytes.get(..36)?;
    let sequence = u16::from_le_bytes([header[2], header[3]]);
    if header[0] != 1 || header[1] != count || !(1..=3 * u16::from(count)).contains(&sequence) {
        return None;
    }
    let masks = bytes.get(36..36 + 3 * width)?;
    if masks.iter().all(|v| *v == 0) {
        return None;
    }
    if n % 8 != 0
        && masks
            .chunks_exact(width)
            .any(|m| m[width - 1] >> (n % 8) != 0)
    {
        return None;
    }
    let mut at = 36 + 3 * width;
    let mut slots = Vec::with_capacity(n);
    for i in 0..n {
        let flags = [0, 1, 2].map(|kind| masks[kind * width + i / 8] & (1 << (i % 8)) != 0);
        if flags[1] {
            let item = bytes.get(at..at + 4)?;
            let percent = u16::from(item[0] & 127);
            let ms = u64::from(u32::from_le_bytes([item[1], item[2], item[3], 0]));
            if item[0] & 128 == 0
                || !(VIEWABLE_PERCENT..=100).contains(&percent)
                || !(VIEWABLE_DURATION_MS..=900_000).contains(&ms)
            {
                return None;
            }
            at += 4;
        }
        slots.push(flags);
    }
    (at == bytes.len()).then_some((sequence, slots))
}

#[test]
fn shared_browser_vector_preserves_occurrences_and_rejects_malformed_frames() {
    let source = include_str!("../../../tests/load/flow_next_wire/vector.hex").trim();
    let bytes: Vec<u8> = (0..source.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&source[i..i + 2], 16).unwrap())
        .collect();
    let (sequence, slots) = decode(&bytes, 65).unwrap();
    use tor_recommendations::domain::flow_engine::wire as engine;
    let production = engine::decode(&bytes, 65).unwrap();
    assert_eq!(production.sequence, sequence);
    assert_eq!(production.tag.as_slice(), &bytes[4..36]);
    assert_eq!(production.masks, [1 | (1 << 64), 1 << 64, 1 << 7]);
    assert_eq!(sequence, 17);
    assert_eq!(slots[0], [true, false, false]);
    assert_eq!(slots[7], [false, false, true]);
    assert_eq!(slots[64], [true, true, false]);
    assert_eq!(slots.iter().filter(|s| s[0]).count(), 2);
    assert_eq!(slots.iter().filter(|s| s[1]).count(), 1);
    assert_eq!(slots.iter().filter(|s| s[2]).count(), 1);
    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end], 65).is_none());
        assert!(engine::decode(&bytes[..end], 65).is_none());
    }
    for (at, value) in [
        (0, 2),
        (1, 64),
        (2, 0),
        (63, 60),
        (63, 187),
        (64, 0),
        (65, 0),
    ] {
        let mut bad = bytes.clone();
        bad[at] = value;
        assert!(decode(&bad, 65).is_none());
        assert!(engine::decode(&bad, 65).is_none());
    }
    let mut extra = bytes;
    extra.push(0);
    assert!(decode(&extra, 65).is_none());
    assert!(engine::decode(&extra, 65).is_none());
}
