//! Independent truth table for direct-purchase entitlement decisions.
use tor_commerce::services::entitlements::{DirectPurchaseRecord, decide_direct_purchase};
use tor_contracts::paid_delivery::{ChapterVersionRef, DenialReason, EntitlementDecision, PositiveId};

// Index bits: admin hold, legal block, hard deletion, refund, canonical readability.
// Codes: 0 = unknown, 1 = locked, 2 = hidden, 3 = refunded, 4 = conditional permit.
const POLICY: [u8; 32] = [
    0, 1, 2, 1, 2, 1, 2, 1,
    3, 1, 2, 1, 2, 1, 2, 1,
    4, 1, 2, 1, 2, 1, 2, 1,
    3, 1, 2, 1, 2, 1, 2, 1,
];

fn check_case(chapter: PositiveId, flags: u8, version: i64) {
    let mask = flags & 31;
    let record = DirectPurchaseRecord {
        purchased_version_id: version,
        admin_hold: mask & 1 != 0,
        legal_blocked: mask & 2 != 0,
        hard_deleted: mask & 4 != 0,
        revoked: mask & 8 != 0,
        canonical_readable: mask & 16 != 0,
    };
    let expected = match POLICY[usize::from(mask)] {
        4 if version > 0 => EntitlementDecision::Allowed {
            pinned: ChapterVersionRef {
                chapter_id: chapter,
                version_id: PositiveId::new(version).expect("positive version"),
            },
        },
        code => EntitlementDecision::Denied {
            reason: match code {
                1 => DenialReason::Locked,
                2 => DenialReason::Hidden,
                3 => DenialReason::Refunded,
                _ => DenialReason::Unknown,
            },
        },
    };
    assert_eq!(decide_direct_purchase(chapter, Some(record)), expected);
    assert_eq!(
        decide_direct_purchase(chapter, None),
        EntitlementDecision::Denied {
            reason: DenialReason::NotPurchased,
        },
    );
}

pub fn check_direct_entitlement(data: &[u8]) {
    let mut bytes = [0; 17];
    let length = bytes.len().min(data.len());
    bytes[..length].copy_from_slice(&data[..length]);
    let chapter = i64::from_le_bytes(bytes[1..9].try_into().expect("fixed length"));
    let chapter = PositiveId::new(chapter.max(1)).expect("positive chapter");
    let version = i64::from_le_bytes(bytes[9..17].try_into().expect("fixed length"));
    check_case(chapter, bytes[0], version);
    check_case(chapter, bytes[0], version.max(1));
    check_case(chapter, bytes[0], version.min(0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_direct_entitlement_states() {
        for chapter in [1, i64::MAX] {
            let chapter = PositiveId::new(chapter).expect("positive chapter");
            for flags in 0..32 {
                for version in [i64::MIN, -1, 0, 1, i64::MAX] {
                    check_case(chapter, flags, version);
                }
            }
        }
    }
}
