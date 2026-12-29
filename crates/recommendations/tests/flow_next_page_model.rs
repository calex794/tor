//! FLOW-NEXT-02: isolated protocol model, not an installed collector.
//! Preserve the existing per-card attribution and observation semantics.
use tor_contracts::exposure::{
    CardObservation, EditorialPlacement, ExposureSurface, PromotionSlot, VIEWABLE_DURATION_MS,
};
use tor_recommendations::domain::exposure::PROOF_TTL_SECONDS;

const MAX_CARDS: usize = 128;
const VERSION: u8 = 1;

fn take_i64(input: &mut &[u8]) -> Result<i64, &'static str> {
    let head: [u8; 8] = input.get(..8).ok_or("truncated id")?.try_into().unwrap();
    *input = &input[8..];
    Ok(i64::from_be_bytes(head))
}

// A versioned ordered occurrence list, not a set of book IDs.
// Surface code 0..4 denotes organic; codes 5..8 denote an editorial
// slot whose surface is defined by the canonical contract.
pub(crate) fn pack(cards: &[CardObservation]) -> Result<Vec<u8>, &'static str> {
    if cards.is_empty() || cards.len() > MAX_CARDS || cards.iter().any(|c| !c.valid()) {
        return Err("invalid manifest");
    }
    let mut out = vec![VERSION, u8::try_from(cards.len()).unwrap()];
    for card in cards {
        out.extend_from_slice(&card.book_id.to_be_bytes());
        if let Some(p) = card.editorial {
            let code = PromotionSlot::ALL
                .iter()
                .position(|slot| *slot == p.slot)
                .unwrap();
            out.push(5 + u8::try_from(code).unwrap());
            out.extend_from_slice(&p.campaign_id.to_be_bytes());
            out.extend_from_slice(&p.revision.to_be_bytes());
        } else {
            let code = ExposureSurface::ALL
                .iter()
                .position(|surface| *surface == card.surface)
                .unwrap();
            out.push(u8::try_from(code).unwrap());
        }
    }
    Ok(out)
}

pub(crate) fn unpack(input: &[u8]) -> Result<Vec<CardObservation>, &'static str> {
    let [version, count]: [u8; 2] = input.get(..2).ok_or("header")?.try_into().unwrap();
    let count = usize::from(count);
    if version != VERSION || !(1..=MAX_CARDS).contains(&count) {
        return Err("header");
    }
    let mut bytes = &input[2..];
    let mut cards = Vec::with_capacity(count);
    for _ in 0..count {
        let book_id = take_i64(&mut bytes)?;
        let (&code, tail) = bytes.split_first().ok_or("tag")?;
        bytes = tail;
        let (surface, editorial) =
            if let Some(&surface) = ExposureSurface::ALL.get(usize::from(code)) {
                (surface, None)
            } else {
                let slot = *PromotionSlot::ALL
                    .get(usize::from(code).checked_sub(5).ok_or("tag")?)
                    .ok_or("tag")?;
                let campaign_id = take_i64(&mut bytes)?;
                let revision = take_i64(&mut bytes)?;
                (
                    slot.surface(),
                    Some(EditorialPlacement {
                        campaign_id,
                        revision,
                        slot,
                    }),
                )
            };
        let card = CardObservation {
            book_id,
            surface,
            editorial,
        };
        if !card.valid() {
            return Err("metadata");
        }
        cards.push(card);
    }
    if !bytes.is_empty() {
        return Err("trailing bytes");
    }
    Ok(cards)
}

fn limit(count: usize) -> u128 {
    assert!((1..=MAX_CARDS).contains(&count));
    u128::MAX >> (MAX_CARDS - count)
}

fn mask_wire(mask: u128, count: usize) -> Result<Vec<u8>, &'static str> {
    if !(1..=MAX_CARDS).contains(&count) || mask & !limit(count) != 0 {
        return Err("mask");
    }
    Ok(mask.to_le_bytes()[..count.div_ceil(8)].to_vec())
}

fn mask_read(bytes: &[u8], count: usize) -> Result<u128, &'static str> {
    if !(1..=MAX_CARDS).contains(&count) || bytes.len() != count.div_ceil(8) {
        return Err("mask width");
    }
    let mut raw = [0; 16];
    raw[..bytes.len()].copy_from_slice(bytes);
    let value = u128::from_le_bytes(raw);
    if value & !limit(count) != 0 {
        return Err("padding");
    }
    Ok(value)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Bits {
    rendered: u128,
    viewed: u128,
    clicked: u128,
}
impl Bits {
    fn union(self) -> u128 {
        self.rendered | self.viewed | self.clicked
    }
    fn difference(self, old: Self) -> Self {
        Self {
            rendered: self.rendered & !old.rendered,
            viewed: self.viewed & !old.viewed,
            clicked: self.clicked & !old.clicked,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Receipt {
    added: Bits,
    denied: Bits,
}

// Model only. The caller must supply independently verified, live authority
// and per-card view-evidence masks. This does not authenticate a browser,
// authorize a campaign, register a page durably, or replace a SQL transaction.
fn apply(
    state: &mut Bits,
    count: usize,
    issued_ms: i64,
    now_ms: i64,
    events: Bits,
    allowed: u128,
    view_evidence: u128,
) -> Result<Receipt, &'static str> {
    if !(1..=MAX_CARDS).contains(&count)
        || (events.union() | allowed | view_evidence | state.union()) & !limit(count) != 0
    {
        return Err("mask");
    }
    let age = now_ms.checked_sub(issued_ms).ok_or("clock")?;
    if !(0..PROOF_TTL_SECONDS * 1000).contains(&age) {
        return Err("expired or future");
    }
    let view_gate = if u64::try_from(age).unwrap() >= VIEWABLE_DURATION_MS {
        allowed & view_evidence
    } else {
        0
    };
    let accepted = Bits {
        rendered: events.rendered & allowed,
        viewed: events.viewed & view_gate,
        clicked: events.clicked & allowed,
    };
    let denied = events.difference(accepted);
    let old = *state;
    state.rendered |= accepted.union();
    state.viewed |= accepted.viewed;
    state.clicked |= accepted.clicked;
    Ok(Receipt {
        added: state.difference(old),
        denied,
    })
}

fn cards(count: usize) -> Vec<CardObservation> {
    (0..count)
        .map(|i| {
            let editorial = (i % 4 == 0).then_some(EditorialPlacement {
                campaign_id: i64::try_from(i + 1).unwrap(),
                revision: i64::MAX,
                slot: PromotionSlot::ALL[(i / 4) % PromotionSlot::ALL.len()],
            });
            CardObservation {
                // Intentionally repeat a book at different occurrences.
                book_id: i64::try_from(i % 11 + 1).unwrap(),
                surface: editorial.map_or(ExposureSurface::ALL[i % 5], |p| p.slot.surface()),
                editorial,
            }
        })
        .collect()
}

#[test]
fn canonical_manifest_roundtrip_and_malformed_input() {
    for count in 1..=MAX_CARDS {
        let cards = cards(count);
        let packed = pack(&cards).unwrap();
        let ads = cards.iter().filter(|c| c.editorial.is_some()).count();
        assert_eq!(packed.len(), 2 + count * 9 + ads * 16);
        assert_eq!(unpack(&packed).unwrap(), cards);
        use tor_recommendations::domain::flow_engine::manifest as engine;
        assert_eq!(engine::pack(&cards).unwrap(), packed);
        assert_eq!(engine::unpack(&packed).unwrap(), cards);
        for end in 0..packed.len() {
            assert!(unpack(&packed[..end]).is_err());
            assert!(engine::unpack(&packed[..end]).is_err());
        }
        let mut extra = packed.clone();
        extra.push(0);
        assert!(unpack(&extra).is_err());
        assert!(engine::unpack(&extra).is_err());
        let mut invalid_tag = packed.clone();
        invalid_tag[10] = 255;
        assert!(unpack(&invalid_tag).is_err());
        assert!(engine::unpack(&invalid_tag).is_err());
        let mut invalid_book = packed;
        invalid_book[2..10].fill(0);
        assert!(unpack(&invalid_book).is_err());
        assert!(engine::unpack(&invalid_book).is_err());
    }
    assert!(pack(&[]).is_err());
    assert!(pack(&cards(MAX_CARDS + 1)).is_err());
    assert!(unpack(&[2, 1]).is_err());
    assert!(unpack(&[VERSION, 0]).is_err());
}

#[test]
fn mask_wire_has_exact_width_and_rejects_noncanonical_padding() {
    for count in 1..=MAX_CARDS {
        let max = limit(count);
        let bytes = mask_wire(max, count).unwrap();
        assert_eq!(bytes.len(), count.div_ceil(8));
        assert_eq!(mask_read(&bytes, count), Ok(max));
        assert!(mask_read(&bytes[..bytes.len() - 1], count).is_err());
        if count % 8 != 0 {
            let mut bad = bytes;
            *bad.last_mut().unwrap() |= 128;
            assert!(mask_read(&bad, count).is_err());
        }
    }
    assert_eq!(mask_wire(limit(65), 65).unwrap().len(), 9);
}

#[test]
fn expiry_early_view_denial_and_out_of_order_retry() {
    let mut state = Bits::default();
    let events = Bits {
        rendered: 0b0100,
        viewed: 0b0011,
        clicked: 0b1001,
    };
    let denied = apply(&mut state, 4, 0, 999, events, 0b0111, 0b0011).unwrap();
    assert_eq!(denied.denied.viewed, 0b0011);
    assert_eq!(denied.denied.clicked, 0b1000);
    assert_eq!(state.rendered, 0b0101);
    assert_eq!(state.viewed, 0);
    assert_eq!(state.clicked, 1);
    let added = apply(&mut state, 4, 0, 1000, events, 0b0111, 0b0011).unwrap();
    assert_eq!(added.added.viewed, 0b0011);
    assert_eq!(added.added.rendered, 0b0010);
    let before = state;
    let retry = apply(&mut state, 4, 0, 1001, events, 0b0111, 0b0011).unwrap();
    assert_eq!(retry.added, Bits::default());
    assert_eq!(state, before);
    assert!(apply(&mut state, 4, 0, PROOF_TTL_SECONDS * 1000, events, 15, 15).is_err());
    assert!(apply(&mut state, 4, 0, -1, events, 15, 15).is_err());
    assert!(apply(&mut state, 4, 0, 1001, events, 16, 15).is_err());
    assert_eq!(state, before);
    assert_eq!(4 - state.viewed.count_ones(), 2);
}

fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}
fn random_mask(seed: &mut u64, count: usize) -> u128 {
    ((u128::from(random(seed)) << 64) | u128::from(random(seed))) & limit(count)
}

#[test]
fn bitmap_deltas_match_independent_per_occurrence_oracle() {
    let mut seed = 0x94d0_49bb_1331_11eb;
    for count in [1, 8, 9, 64, 65, 127, 128] {
        let mut state = Bits::default();
        let mut naive = vec![[false; 3]; count];
        for step in 0..1024 {
            if step % 16 == 0 {
                state = Bits::default();
                naive.fill([false; 3]);
            }
            let events = Bits {
                rendered: random_mask(&mut seed, count),
                viewed: random_mask(&mut seed, count),
                clicked: random_mask(&mut seed, count),
            };
            let allowed = random_mask(&mut seed, count);
            let evidence = random_mask(&mut seed, count);
            let now = if step % 5 == 0 { 999 } else { 1000 };
            let actual = apply(&mut state, count, 0, now, events, allowed, evidence).unwrap();
            let mut expected = Receipt::default();
            let mut expected_state = Bits::default();
            for (i, old) in naive.iter_mut().enumerate() {
                let bit = 1_u128 << i;
                let requests =
                    [events.rendered, events.viewed, events.clicked].map(|m| m & bit != 0);
                let access = allowed & bit != 0;
                let accepted = [
                    requests[0] && access,
                    requests[1] && access && now >= 1000 && evidence & bit != 0,
                    requests[2] && access,
                ];
                let next = [
                    old[0] || accepted.iter().any(|v| *v),
                    old[1] || accepted[1],
                    old[2] || accepted[2],
                ];
                if next[0] && !old[0] {
                    expected.added.rendered |= bit;
                }
                if next[1] && !old[1] {
                    expected.added.viewed |= bit;
                }
                if next[2] && !old[2] {
                    expected.added.clicked |= bit;
                }
                if requests[0] && !accepted[0] {
                    expected.denied.rendered |= bit;
                }
                if requests[1] && !accepted[1] {
                    expected.denied.viewed |= bit;
                }
                if requests[2] && !accepted[2] {
                    expected.denied.clicked |= bit;
                }
                if next[0] {
                    expected_state.rendered |= bit;
                }
                if next[1] {
                    expected_state.viewed |= bit;
                }
                if next[2] {
                    expected_state.clicked |= bit;
                }
                *old = next;
            }
            assert_eq!(actual, expected);
            assert_eq!(state, expected_state);
        }
    }
}
