//! Repeated actual manual tariff changes on already verified editions.
use super::*;

pub(super) const SWITCHES: usize = 500;

pub(super) async fn verify<S: PrivateObjectStore>(
    url: &str,
    books: &PgPaidStorage,
    (owner, book): (i64, i64),
    (good, failed): (&PgSelectedChapterSource<S>, &PgSelectedChapterSource<S>),
    pinned: ChapterVersionRef,
) {
    let mut expected = books
        .inspect_owned_tariff_candidate(owner, book, pinned)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(expected.price_amount, 0);
    let initial = expected.clone();
    let chapter = pinned.chapter_id.get();
    let versions = scalar(
        url,
        &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}"),
    );
    let receipts = receipt_count(url, chapter);
    let started = std::time::Instant::now();
    for index in 0..SWITCHES {
        let new_price = if index % 2 == 0 { 175 } else { 0 };
        let key = generate_session_token();
        let change = ManualTariffChange {
            actor: owner,
            book,
            expected: &expected,
            new_price,
            command_key: &key,
        };
        let id = switch_verified_manual_tariff(books, good, change)
            .await
            .unwrap();
        assert!(id > 0);
        if index == 0 || index + 1 == SWITCHES {
            assert_eq!(
                switch_verified_manual_tariff(books, failed, change).await,
                Ok(id)
            );
        }
        expected.price_amount = new_price;
        expected.chapter_revision += 1;
    }
    assert_eq!(expected.price_amount, initial.price_amount);
    assert_eq!(
        books
            .inspect_owned_tariff_candidate(owner, book, pinned)
            .await
            .unwrap(),
        Some(expected)
    );
    assert_eq!(
        scalar(
            url,
            &format!("SELECT count(*) FROM chapter_versions WHERE chapter_id={chapter}")
        ),
        versions
    );
    assert_eq!(
        receipt_count(url, chapter),
        receipts + i64::try_from(SWITCHES).unwrap()
    );
    println!(
        "DROP_U_TARIFF_STRESS committed={SWITCHES} elapsed_ms={}",
        started.elapsed().as_millis()
    );
}

fn receipt_count(url: &str, chapter: i64) -> i64 {
    scalar(
        url,
        &format!(
            "SELECT count(*) FROM chapter_tariff_transition_receipts WHERE chapter_id={chapter}"
        ),
    )
}
