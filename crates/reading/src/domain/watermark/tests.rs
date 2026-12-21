use super::*;

const TEST_KEY: [u8; 32] = [42; 32];
const SCOPE: Scope = Scope {
    key_version: 7,
    account_id: 11,
    chapter_id: 13,
    version_id: 17,
};

fn fingerprint(scheme: Scheme) -> Fingerprint {
    Fingerprint::derive(&TEST_KEY, SCOPE, scheme).unwrap()
}

#[test]
fn independent_hmac_vectors_and_domain_separation() {
    // Python stdlib hmac/hashlib over the specified fixed-width byte encoding.
    let single = fingerprint(Scheme::SingleV1);
    let paired = fingerprint(Scheme::PairedV1);
    assert_eq!(hex::encode(single.code), "46f1fbf4c282cdbd468e82fc96247f10");
    assert_eq!(hex::encode(paired.code), "802c82b13c5fa3f9798066af199341ab");
    for scope in [
        Scope {
            account_id: 12,
            ..SCOPE
        },
        Scope {
            chapter_id: 14,
            ..SCOPE
        },
        Scope {
            version_id: 18,
            ..SCOPE
        },
        Scope {
            key_version: 8,
            ..SCOPE
        },
    ] {
        let other = Fingerprint::derive(&TEST_KEY, scope, Scheme::PairedV1).unwrap();
        assert_ne!(other.code, paired.code);
    }
    let rotated = Fingerprint::derive(&[43; 32], SCOPE, Scheme::PairedV1).unwrap();
    assert_ne!(rotated.code, paired.code);
    assert!(matches!(
        Fingerprint::derive(
            &TEST_KEY,
            Scope {
                account_id: 0,
                ..SCOPE
            },
            Scheme::PairedV1
        ),
        Err(Error::InvalidScope)
    ));
}

#[test]
fn paired_full_corpus_restores_all_independent_bits_and_source() {
    let corpus = [
        "История о городе в долине и о дороге домой. ",
        "Да нет мы скоро вернёмся и снова поговорим. ",
        "Input values and output bytes follow exact rules. ",
        "Привет мир 🙂 café e\u{301} X\u{200b}Y NB\u{a0}SP. ",
        "А Б В Г Д Е Ж З И К Л М Н О П Р. ",
        "中文 日本語 한글 文本 空格 章节. ",
    ];
    for phrase in corpus {
        let source = phrase.repeat(100);
        let layout = Layout::new(&source, Scheme::PairedV1, Limits::READER).unwrap();
        for account_id in 1..=32 {
            let fp = Fingerprint::derive(
                &TEST_KEY,
                Scope {
                    account_id,
                    ..SCOPE
                },
                Scheme::PairedV1,
            )
            .unwrap();
            let marked = layout.encode(&fp).unwrap();
            assert_eq!(marked.restore(), source);
            assert_eq!(layout.encode(&fp).unwrap().as_str(), marked.as_str());
            let capacity = layout.capacity();
            assert_eq!(marked.insertions(), capacity.insertion_ceiling);
            let comparison = layout
                .observe(marked.as_str())
                .unwrap()
                .compare_pair(&fp)
                .unwrap();
            assert_eq!(comparison.matching, capacity.independent_bits);
            assert_eq!(
                comparison.mismatching + comparison.erased + comparison.conflicting,
                0
            );
            let blank = layout.observe(&source).unwrap().compare_pair(&fp).unwrap();
            assert_eq!(blank.matching, 0);
            assert_eq!(blank.erased, capacity.independent_bits);
        }
    }
}

#[test]
fn single_position_presence_is_not_a_paired_identity_claim() {
    let source = "alpha beta gamma delta ".repeat(150);
    let layout = Layout::new(&source, Scheme::SingleV1, Limits::READER).unwrap();
    let fp = fingerprint(Scheme::SingleV1);
    let marked = layout.encode(&fp).unwrap();
    let seen = layout.observe(marked.as_str()).unwrap();
    let positive = (0..layout.capacity().independent_bits)
        .filter(|&bit| fp.bit(bit))
        .count();
    assert_eq!(seen.positive_observations(), positive);
    assert_eq!(seen.compare_pair(&fp), None);
    assert_eq!(marked.restore(), source);
    assert!(matches!(
        layout.encode(&fingerprint(Scheme::PairedV1)),
        Err(Error::SchemeMismatch)
    ));
    assert_eq!(layout.observe(&source).unwrap().positive_observations(), 0);
}

#[test]
fn paired_missing_and_double_marks_do_not_become_certain_bits() {
    let source = "a b c d e f g h";
    let limits = Limits {
        max_insertions: 1,
        ..Limits::READER
    };
    let layout = Layout::new(source, Scheme::PairedV1, limits).unwrap();
    let fp = fingerprint(Scheme::PairedV1);
    let slot = &layout.slots[0];
    let mut both = source.to_owned();
    both.insert(slot.second.unwrap().byte, MARK);
    both.insert(slot.first.byte, MARK);
    // A one-slot pair may contain two illicit marks, within the full chapter
    // input cap but above the valid representation's insertion budget.
    // The full extractor must not produce an identity observation.
    assert!(layout.observe(&both).is_err());
    let erased = layout.observe(source).unwrap().compare_pair(&fp).unwrap();
    assert_eq!(erased.erased, 1);
    let marked = layout.encode(&fp).unwrap();
    let comparison = layout
        .observe(marked.as_str())
        .unwrap()
        .compare_pair(&fp)
        .unwrap();
    assert_eq!(comparison.matching, 1);
}

#[test]
fn conflicting_repetitions_are_not_majority_votes() {
    let source = "a b c d e f g h i j k l";
    let layout = Layout::new(source, Scheme::PairedV1, Limits::READER).unwrap();
    // Two slots: one has both carriers, a different slot has neither.
    // Total byte overhead stays within the maximum valid insertion budget.
    let slot = &layout.slots[0];
    let mut both = source.to_owned();
    both.insert(slot.second.unwrap().byte, MARK);
    both.insert(slot.first.byte, MARK);
    let result = layout.observe(&both).unwrap();
    assert_eq!(result.bit(0), Some(BitEvidence::Conflict));
    assert_eq!(result.bit(1), Some(BitEvidence::Unknown));
    assert_eq!(
        BitEvidence::Zero.merge(BitEvidence::One),
        BitEvidence::Conflict
    );
    assert_eq!(
        BitEvidence::Conflict.merge(BitEvidence::Zero),
        BitEvidence::Conflict
    );
}

#[test]
fn known_fragments_erase_outside_pairs_and_reject_edits() {
    let source = "word ".repeat(600);
    let layout = Layout::new(&source, Scheme::PairedV1, Limits::READER).unwrap();
    let fp = fingerprint(Scheme::PairedV1);
    let marked = layout.encode(&fp).unwrap();
    let end = 777;
    let count = marked
        .positions()
        .iter()
        .enumerate()
        .filter(|&(i, &pos)| pos - i <= end)
        .count();
    let fragment = &marked.as_str()[..end + 3 * count];
    let comparison = layout
        .observe_aligned(0..end, fragment)
        .unwrap()
        .compare_pair(&fp)
        .unwrap();
    assert!(comparison.matching > 0);
    assert_eq!(comparison.mismatching + comparison.conflicting, 0);
    assert!(comparison.erased > 0);
    assert!(layout.observe_aligned(0..end, "edited").is_err());
    assert!(layout
        .observe_aligned(0..source.len() + 1, &source)
        .is_err());
    assert!(layout.observe(&format!("{source}{MARK}")).is_err());
}

#[test]
fn representation_limits_short_chinese_and_original_controls() {
    let full = "a ".repeat(25_000);
    let layout = Layout::new(&full, Scheme::PairedV1, Limits::READER).unwrap();
    assert_eq!(layout.capacity().insertion_ceiling, 0);
    let emoji = "🙂".repeat(50_000);
    let layout = Layout::new(&emoji, Scheme::PairedV1, Limits::READER).unwrap();
    assert_eq!(layout.capacity().independent_bits, 0);
    let cjk = "不包含空格的中文";
    assert_eq!(
        Layout::new(cjk, Scheme::PairedV1, Limits::READER)
            .unwrap()
            .capacity()
            .independent_bits,
        0
    );
    let source = "A  B X\u{200b}Y \t Z\r\n e\u{301} F G H";
    let layout = Layout::new(source, Scheme::PairedV1, Limits::READER).unwrap();
    let marked = layout.encode(&fingerprint(Scheme::PairedV1)).unwrap();
    assert_eq!(marked.restore(), source);
    let source = "a b c d e f g h i j k";
    let limits = Limits {
        max_chars: 100,
        max_bytes: source.len() + 5,
        max_insertions: 100,
    };
    let layout = Layout::new(source, Scheme::PairedV1, limits).unwrap();
    assert_eq!(layout.capacity().insertion_ceiling, 1);
    assert!(matches!(
        Layout::new(&"a".repeat(50_001), Scheme::PairedV1, Limits::READER),
        Err(Error::SourceTooLarge)
    ));
}

#[test]
fn utf16_projection_preserves_original_marks_and_rejects_split_surrogates() {
    let source = "А Б 🙂 X\u{200b}Y В Г Д Е";
    let layout = Layout::new(source, Scheme::PairedV1, Limits::READER).unwrap();
    let marked = layout.encode(&fingerprint(Scheme::PairedV1)).unwrap();
    assert_eq!(marked.restore(), source);
    assert_eq!(marked.source_utf16_len(), source.encode_utf16().count());
    assert_eq!(
        marked.display_utf16_len(),
        marked.as_str().encode_utf16().count()
    );
    for (index, &pos) in marked.positions().iter().enumerate() {
        assert_eq!(marked.project_offset(pos), Some(pos - index));
        assert_eq!(marked.project_offset(pos + 1), Some(pos - index));
        assert_eq!(marked.project_range(pos..pos + 1), None);
    }
    let mut at = 0;
    for ch in marked.as_str().chars() {
        assert!(marked.project_offset(at).is_some());
        if ch.len_utf16() == 2 {
            assert_eq!(marked.project_offset(at + 1), None);
        }
        at += ch.len_utf16();
    }
    assert_eq!(
        marked.project_range(0..at),
        Some(0..source.encode_utf16().count())
    );
    assert_eq!(marked.project_offset(at + 1), None);
}

#[test]
fn layout_uses_bounded_repetitions_and_account_independent_carriers() {
    let source = "alpha beta gamma delta ".repeat(3000);
    let layout = Layout::new(&source, Scheme::PairedV1, Limits::LAB).unwrap();
    assert_eq!(layout.capacity().independent_bits, CODE_BITS);
    assert_eq!(layout.capacity().repetitions, MAX_REPETITIONS);
    assert_eq!(layout.capacity().insertion_ceiling, MAX_MARKS);
    let fp = fingerprint(Scheme::PairedV1);
    let marked = layout.encode(&fp).unwrap();
    let comparison = layout
        .observe(marked.as_str())
        .unwrap()
        .compare_pair(&fp)
        .unwrap();
    assert_eq!(comparison.matching, CODE_BITS);
    assert_eq!(marked.as_str().len() - source.len(), MARK_BYTES * MAX_MARKS);
}

#[test]
fn unknown_fragment_recovers_unique_alignment_and_preserved_bits() {
    use std::fmt::Write;

    let mut source = String::new();
    for index in 0..400 {
        write!(source, "word{index} ").unwrap();
    }
    let layout = Layout::new(&source, Scheme::PairedV1, Limits::READER).unwrap();
    let fp = fingerprint(Scheme::PairedV1);
    let marked = layout.encode(&fp).unwrap();
    let start = source.find("word57 ").unwrap();
    let end = source.find("word253 ").unwrap();
    // The test fixture is ASCII, so canonical bytes equal UTF-16 offsets.
    let display = |offset: usize| {
        offset
            + MARK_BYTES
                * marked
                    .positions()
                    .iter()
                    .enumerate()
                    .filter(|&(i, &pos)| pos - i <= offset)
                    .count()
    };
    let fragment = &marked.as_str()[display(start)..display(end)];
    let (range, evidence) = layout.observe_fragment(fragment).unwrap();
    assert_eq!(range, start..end);
    let comparison = evidence.compare_pair(&fp).unwrap();
    assert!(comparison.matching > 0);
    assert_eq!(comparison.mismatching + comparison.conflicting, 0);
    assert!(comparison.erased > 0);
}

#[test]
fn unknown_fragment_rejects_repeated_overlapping_and_edited_text() {
    let source = "aaa repeat repeat tail";
    let layout = Layout::new(source, Scheme::PairedV1, Limits::READER).unwrap();
    assert!(matches!(
        layout.observe_fragment("aa"),
        Err(FragmentError::Ambiguous)
    ));
    assert!(matches!(
        layout.observe_fragment("repeat"),
        Err(FragmentError::Ambiguous)
    ));
    assert!(matches!(
        layout.observe_fragment("edited"),
        Err(FragmentError::NotFound)
    ));
    assert!(matches!(
        layout.observe_fragment("\u{200b}"),
        Err(FragmentError::Empty)
    ));
    assert!(matches!(
        layout.observe_fragment(&"x".repeat(100)),
        Err(FragmentError::TooLarge)
    ));
}

#[test]
fn unknown_fragment_preserves_genuine_controls_and_unicode_boundaries() {
    let source = "Начало 🙂 alpha x\u{200b}y beta gamma конец";
    let layout = Layout::new(source, Scheme::PairedV1, Limits::READER).unwrap();
    let fp = fingerprint(Scheme::PairedV1);
    let marked = layout.encode(&fp).unwrap();
    let (range, evidence) = layout.observe_fragment(marked.as_str()).unwrap();
    assert_eq!(range, 0..source.len());
    assert_eq!(
        evidence.compare_pair(&fp).unwrap().matching,
        layout.capacity().independent_bits
    );
    assert!(matches!(
        layout.observe_fragment(&source.replace(MARK, "")),
        Err(FragmentError::InvalidEvidence(Error::InvalidAlignment))
    ));
    assert!(matches!(
        layout.observe_fragment("y beta"),
        Err(FragmentError::Ambiguous)
    ));
    let (range, evidence) = layout.observe_fragment("🙂 alpha").unwrap();
    assert_eq!(&source[range], "🙂 alpha");
    assert_eq!(evidence.compare_pair(&fp).unwrap().matching, 0);
}

#[test]
fn unknown_fragment_without_marks_is_not_positive_evidence() {
    let source = "alpha unique beta gamma delta";
    let layout = Layout::new(source, Scheme::PairedV1, Limits::READER).unwrap();
    let fp = fingerprint(Scheme::PairedV1);
    let (range, evidence) = layout.observe_fragment("unique beta gamma").unwrap();
    assert_eq!(&source[range], "unique beta gamma");
    let comparison = evidence.compare_pair(&fp).unwrap();
    assert_eq!(comparison.matching, 0);
    assert_eq!(comparison.mismatching + comparison.conflicting, 0);
    assert_eq!(comparison.erased, layout.capacity().independent_bits);
}

#[test]
fn shared_marks_across_multiple_copies_only_retain_unanimous_bits() {
    let source = "alpha beta gamma delta ".repeat(300);
    let layout = Layout::new(&source, Scheme::PairedV1, Limits::READER).unwrap();
    let fps: Vec<_> = (1..=8)
        .map(|account_id| {
            Fingerprint::derive(
                &TEST_KEY,
                Scope {
                    account_id,
                    ..SCOPE
                },
                Scheme::PairedV1,
            )
            .unwrap()
        })
        .collect();
    let outsider = fingerprint(Scheme::PairedV1);
    for participants in [2, 4, 8] {
        let group = &fps[..participants];
        let mut shared = String::new();
        let mut cursor = 0;
        for slot in &layout.slots {
            let bit = group[0].bit(slot.bit);
            if group.iter().all(|fp| fp.bit(slot.bit) == bit) {
                let carrier = if bit {
                    slot.second.unwrap()
                } else {
                    slot.first
                };
                shared.push_str(&source[cursor..carrier.byte]);
                shared.push(MARK);
                cursor = carrier.byte;
            }
        }
        shared.push_str(&source[cursor..]);
        let evidence = layout.observe(&shared).unwrap();
        let unanimous = (0..CODE_BITS)
            .filter(|&bit| group.iter().all(|fp| fp.bit(bit) == group[0].bit(bit)))
            .count();
        for fp in group {
            let comparison = evidence.compare_pair(fp).unwrap();
            assert_eq!(comparison.matching, unanimous);
            assert_eq!(comparison.erased, CODE_BITS - unanimous);
            assert_eq!(comparison.mismatching + comparison.conflicting, 0);
        }
        let unrelated = evidence.compare_pair(&outsider).unwrap();
        assert_eq!(unrelated.matching + unrelated.mismatching, unanimous);
        assert_eq!(unrelated.erased, CODE_BITS - unanimous);
        assert_eq!(unrelated.conflicting, 0);
    }
}

#[test]
fn complete_removal_is_an_erasure_not_an_account_match() {
    let source = "alpha beta gamma delta ".repeat(300);
    let layout = Layout::new(&source, Scheme::PairedV1, Limits::READER).unwrap();
    let fp = fingerprint(Scheme::PairedV1);
    let marked = layout.encode(&fp).unwrap();
    let cleaned = marked.as_str().replace(MARK, "");
    assert_eq!(cleaned, source);
    let comparison = layout.observe(&cleaned).unwrap().compare_pair(&fp).unwrap();
    assert_eq!(comparison.erased, CODE_BITS);
    assert_eq!(comparison.matching + comparison.mismatching, 0);
    assert_eq!(comparison.conflicting, 0);
}
