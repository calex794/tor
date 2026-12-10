use super::{PgPublicCoverPublications, PublicCoverKind, PublicCoverPublication};

#[test]
fn publication_kind_names_are_const_and_exact() {
    const CARD: &str = PgPublicCoverPublications::kind_name(PublicCoverKind::Card);
    const MAIN: &str = PgPublicCoverPublications::kind_name(PublicCoverKind::Main);
    assert_eq!((CARD, MAIN), ("card", "main"));
}

#[test]
fn exact_immutable_key_and_segment_safe_yandex_purge_path() {
    let mut value = PublicCoverPublication {
        id: 1,
        book_id: 950,
        job_id: 20,
        slot_revision: 7,
        variant_name: "card".into(),
        sha256: [0xab; 32],
        size_bytes: 100,
        lease_epoch: 0,
    };
    let expected = format!("public/covers/950/7/card-{}.webp", "ab".repeat(32));
    assert_eq!(value.object_key(), expected);
    assert_eq!(value.purge_path(), format!("/{expected}*"));
    assert!(!value.purge_path().contains(".."));

    value.sha256 = std::array::from_fn(|i| [0x00, 0x0f, 0x10, 0xff][i % 4]);
    let expected = format!("public/covers/950/7/card-{}.webp", "000f10ff".repeat(8));
    assert_eq!(value.object_key(), expected);
    assert_eq!(value.purge_path(), format!("/{expected}*"));
}
