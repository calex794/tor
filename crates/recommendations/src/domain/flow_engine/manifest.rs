//! Canonical ordered occurrence manifest. Metadata originates only in trusted renderers.
use tor_contracts::exposure::{
    CardObservation, EditorialPlacement, ExposureSurface, PromotionSlot,
};

pub const MAX_CARDS: usize = 128;
const VERSION: u8 = 1;

fn take_i64(input: &mut &[u8]) -> Result<i64, &'static str> {
    let head: [u8; 8] = input.get(..8).ok_or("truncated id")?.try_into().unwrap();
    *input = &input[8..];
    Ok(i64::from_be_bytes(head))
}

// A versioned ordered occurrence list, not a set of book IDs.
// Surface code 0..4 denotes organic; codes 5..8 denote an editorial
// slot whose surface is defined by the canonical contract.
pub fn pack(cards: &[CardObservation]) -> Result<Vec<u8>, &'static str> {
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

pub fn unpack(input: &[u8]) -> Result<Vec<CardObservation>, &'static str> {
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
